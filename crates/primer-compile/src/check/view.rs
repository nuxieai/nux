//! Views (phase 7): what a component shows, and what a tap on it runs.
//!
//! A view reads; it never writes. Each element's content and attributes
//! are typed in the component's own context with no type handed in, since
//! no table of the plan fixes one for a property ([`Shown`]); each is then
//! fixed when the plan is made or read as the view runs, by the one rule
//! of what is fixed ([`Checker::unfixed`]). `press=` names what a tap runs
//! through the one rule of what a name where something runs denotes
//! ([`Checker::runnable`]), and it runs later, on the tap, so it is
//! checked in a context of its own ([`Checker::later`]). An `if` is a
//! boolean and narrows nothing under it: the machine works out every
//! binding of an instance whether or not its object shows, so a value
//! read there as known not to be `none` could be read while it is.
//!
//! An element's position in its view is what it is; its `id` is its scene
//! name. Within a component a scene name denotes exactly one object, so
//! one check ([`Checker::element_id`]) holds every `id` apart from every
//! other (`id.twice`) and from the names an object takes on its own
//! ([`words::GIVEN_NAMES`]: `root`, and the empty text of an object with no
//! `id`; `name.reserved`). Each element is checked once and
//! each name in it found once, so the work is linear in the view, and the
//! reader bounds how deep a view goes ([`crate::limits::MAX_LEVELS`]).

use std::rc::Rc;
use std::sync::Arc;

use crate::hashed::{HashMap, HashSet};

use super::expected::{Condition, Expected, Plain, Want};
use super::meter::Meter;
use super::look::Within;
use super::motion::KeyedOn;
use super::near::{Listing, Pick, Reads, Takes, What};
use super::expr::{CaseAt, Found, NoWord, Place, Space};
use super::flow::{ChangeKind, Filler, Runnable, called};
use super::graph::{self, Edge};
use super::names::Declares;
use super::scope::Row;
use super::types::{bare, is_poison, poison};
use super::{Checker, Cx, Item, Member, Site};
use crate::checked::{self as out, AttributeDecl, AttributeFrom, Canvas, CanvasInput, CanvasInputKind, CanvasInputValue, Chosen, ComponentId, Content, ElementDecl, EnumId, ForDecl, ImageFit, InputDecl, Model3d, Model3dSource, OptionDecl, Picture, PictureChoice, PictureChoices, Press, ProgressDecl, RuntimePicture, Scene3d, Scene3dEnvironment, Scene3dEvent, Scene3dEventKind, Scene3dInput, Scene3dInputKind, Scene3dInputValue, Scheme, SelectDecl, Shader, ShaderEffect, ShaderGeometry, ShaderInput, ShaderInputKind, ShaderInputValue, ShaderPaint, Shown, SliderDecl, StyleLines, ToggleDecl, Ty, UseDecl, Video, VideoAsset, VideoAudioPolicy, VideoPoster, VideoSource, ViewNode};
use primer_plan::field::{Appearance, InputKind};
use primer_plan::limits::MAX_ARMS;
use crate::limits::{MAX_ASSET_BYTES, MAX_ASSET_MB, MAX_ASSETS_BYTES, MAX_ASSETS_MB, MAX_PICTURE_PIXELS, MAX_PICTURE_SIDE};
use crate::refusals::{self as ids, Edit, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span, along, count};
use crate::words;

/// The ids given so far in one component's view.
pub(super) type Named<'a> = HashMap<&'a str, ()>;

/// A `for` line of a view, as written, and what it holds.
#[derive(Clone, Copy)]
struct ForLine<'a> {
    span: Span,
    item: &'a syn::Name,
    index: Option<&'a syn::Name>,
    list: &'a syn::Expr,
    attributes: &'a [syn::Attribute],
    body: &'a [syn::Node],
}

/// An `input` found under an element: where it is written, and the
/// outermost use in the element's own view it was reached through, when
/// it was ([`Checker::inputs_in`]).
struct FieldAt<'v> {
    file: usize,
    at: Span,
    tag: &'v str,
    through: Option<&'v syn::Name>,
}

/// What holds the lines of a view: an element, which a `for`'s rows sit
/// in, a paragraph of runs, or nothing, at the top of the view, as a
/// side of an `if` or as a case of a `match`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Element,
    Paragraph,
    Top,
    Side,
    /// A side of an `if` written on an `else if` line.
    ElseIf,
    Case,
}

/// An element checked up to its children, boxed so the element's own locals
/// do not sit on the call stack while its children are checked.
struct CheckedElement {
    file: usize,
    tag: &'static str,
    is_run: bool,
    paragraph: bool,
    words_and_runs: bool,
    refused_shown: bool,
    inherited: Option<Vec<AttributeDecl>>,
    decl: Box<ElementDecl>,
}

/// What a row of the stack takes, said where a row names no component.
const ROW_SHOWS: &str = "a row shows a component in reach, by its name";

/// The fix where a row names no component: a tag is no answer there.
const ROW_FIX: Remedy = Remedy::here(Written::StackRowNotComponent, "Write the name of a component this file declares or brings in with `use`.");

struct SlotCheckEnv<'b> {
    parent: Option<&'b SlotCheckEnv<'b>>,
    fills: std::collections::BTreeMap<Option<String>, &'b [ViewNode]>,
    abstract_unbound: bool,
    use_site: Option<(usize, Span, &'b str)>,
}

/// Returns `(is_pure_compile_time, mentions_has_slot)`.
fn pure_has_slot_parts(meter: &Meter, expr: &out::Expr) -> (bool, bool) {
    if !meter.charge(1) {
        return (false, false);
    }
    match &expr.kind {
        out::ExprKind::Call(out::Call::HasSlot(_)) => (true, true),
        out::ExprKind::Boolean(_) | out::ExprKind::Number(_) => (true, false),
        out::ExprKind::Not(inner) => pure_has_slot_parts(meter, inner),
        out::ExprKind::Binary {
            operator: syn::Operator::And | syn::Operator::Or | syn::Operator::Equal | syn::Operator::NotEqual,
            left,
            right,
        } => {
            let (lp, lh) = pure_has_slot_parts(meter, left);
            let (rp, rh) = pure_has_slot_parts(meter, right);
            (lp && rp, lh || rh)
        }
        out::ExprKind::If { condition, then, otherwise } => {
            let (cp, ch) = pure_has_slot_parts(meter, condition);
            let (tp, th) = pure_has_slot_parts(meter, then);
            let (op, oh) = pure_has_slot_parts(meter, otherwise);
            (cp && tp && op, ch || th || oh)
        }
        _ => (false, false),
    }
}

/// Whether `expr` is a compile-time-only condition built from `has_slot(...)`
/// that folds away completely during specialization and never toggles at runtime.
fn is_compile_time_has_slot(meter: &Meter, expr: &out::Expr) -> bool {
    let (pure, has_slot) = pure_has_slot_parts(meter, expr);
    pure && has_slot
}

impl<'a> Checker<'a> {
    /// Phase 7: every component's view, once every action is checked.
    pub(super) fn views(&mut self) {
        self.styles();
        for component in self.meter.each(0..self.components.len()) {
            let Some((file, comp_span, nodes)) = self.components.get(component).and_then(|info| Some((info.file, info.syntax.span, info.view_syntax?))) else { continue };
            self.meter.note_span(file, comp_span);
            let mut named = Named::new();
            self.view_holder = None;
            self.view_parents.clear();
            self.view_steps.clear();
            self.view_child_index = 0;
            let mut view = self.view_nodes(component, nodes, false, Held::Top, &mut named);
            self.place_tags(component, &mut view);
            // Resolve `scroll-timeline` and `animation-timeline` across this
            // component's view before headings join elements.
            self.scroll_timelines(component, &mut view);
            // Resolve component-/row-scoped `anchor` and `overlay` bindings.
            self.anchors_and_overlays(component, &mut view);
            // Where each `id` is, for a heading of a block and a test's
            // `tap` (`test`).
            let (host_tags, host_tag_meta) = self
                .components
                .get(component)
                .map_or((&[][..], &[][..]), |info| (info.host_tags.as_slice(), info.host_tag_meta.as_slice()));
            let places = self.places(&view, host_tags, host_tag_meta, named);
            let fallback_slots = self.check_children_once_per_branch(component, &view);
            if let Some(info) = self.components.get_mut(component) {
                for slot_decl in self.meter.each(info.slots.iter_mut()) {
                    if fallback_slots.contains(&slot_decl.name) {
                        slot_decl.has_fallback = true;
                    }
                }
                info.view = view;
                info.ids = places;
            }
        }
        // Each component's `animator`, whose states play blocks of
        // headings, once its view is checked.
        self.animators();
        // Each block's headings, once every view is checked: a heading may
        // name an element a use draws or an inner part of an `svg`.
        self.headings();
        // Walk each `svg` drawing once every animation and `animator` state
        // keying its parts has been joined.
        self.finalize_svgs();
        // `motion.two_writers`: check every element across all `transition=`
        // attributes, own animations, enter animations, and joined headings /
        // animator states once headings are resolved.
        self.check_motion_two_writers();
        // Each element's `visibility` keyed on one clock, once headings are
        // joined.
        self.veil_clocks();
        // Keyed border widths on sides whose `border-*-style` is or may be
        // `"none"`, across own animations, joined headings and animator states.
        self.border_keys();
        // The root's view in a table program, once every other view is
        // checked: a row's swipe reads the controls of what it shows.
        self.stack_view();
        self.uses_itself();
        self.check_use_overrides();
        self.check_canvas_component_motions();
        self.check_exit_placements();
        self.check_presentation_timelines();
        self.check_slot_uses();
        self.check_host_element_ids();
        self.check_recordings();
        self.islands();
        self.placeholders();
    }

    /// Refuses any `canvas` `Input<Component>` whose target component (directly
    /// or through a component it uses) declares animations, transitions,
    /// scroll/drag timelines, or an `animator`: `commit_artboard_instance`
    /// snapshots static artboard trees without runtime command-driven motions,
    /// so animated targets would render frozen at their initial frame (for
    /// example stuck invisible at `opacity=0`).
    fn check_canvas_component_motions(&mut self) {
        let mut found: Vec<(usize, Span, String, usize)> = Vec::new();
        for (comp_idx, info) in self.meter.each(self.components.iter().enumerate()) {
            Self::collect_canvas_component_inputs(self.meter, info.file, &info.view, &mut found);
            let _ = comp_idx;
        }
        for (file, span, input_name, target) in self.meter.each(found) {
            let Some(motion_kind) = self.component_has_motion(target) else {
                continue;
            };
            let target_name = self
                .components
                .get(target)
                .map_or("that component", |info| info.syntax.name.text.as_str())
                .to_owned();
            let message = format!(
                "`{target_name}` uses {motion_kind}, and `{input_name}` (`Input<Component>`) takes a static component without animations or transitions"
            );
            let fix = Remedy::written_ways(
                Written::CanvasInputComponentAnimated,
                format!("Pass a static component to `{input_name}`, or remove {motion_kind} from `{target_name}`."),
                2,
            );
            self.refuse(file, span, ids::CANVAS_INPUT_VALUE, message, fix);
        }
    }

    fn collect_canvas_component_inputs(
        meter: &Meter,
        file: usize,
        nodes: &[ViewNode],
        out: &mut Vec<(usize, Span, String, usize)>,
    ) {
        for node in meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    if let Some(canvas) = &element.canvas {
                        for input in meter.each(&canvas.inputs) {
                            if let CanvasInputValue::Component(target) = input.value {
                                out.push((file, input.span, input.name.text.clone(), target.0));
                            }
                        }
                    }
                    Self::collect_canvas_component_inputs(meter, file, &element.children, out);
                }
                ViewNode::Use(used) => {
                    Self::collect_canvas_component_inputs(meter, file, &used.children, out);
                    for slot_fill in meter.each(&used.named_slots) {
                        Self::collect_canvas_component_inputs(meter, file, &slot_fill.nodes, out);
                    }
                }
                ViewNode::For(for_decl) => {
                    if for_decl.inline {
                        Self::collect_canvas_component_inputs(meter, file, &for_decl.body, out);
                    } else {
                        Self::collect_canvas_component_inputs(meter, file, &for_decl.row.children, out);
                        for slot_fill in meter.each(&for_decl.row.named_slots) {
                            Self::collect_canvas_component_inputs(meter, file, &slot_fill.nodes, out);
                        }
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    Self::collect_canvas_component_inputs(meter, file, core::slice::from_ref(then.as_ref()), out);
                    if let Some(otherwise) = otherwise {
                        Self::collect_canvas_component_inputs(meter, file, core::slice::from_ref(otherwise.as_ref()), out);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in meter.each(cases) {
                        Self::collect_canvas_component_inputs(meter, file, core::slice::from_ref(&case.shows), out);
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    Self::collect_canvas_component_inputs(meter, file, fallback, out);
                }
            }
        }
    }

    /// Whether `start`, or any component its view uses (directly, via `for`,
    /// or via nested `Input<Component>`), declares animations, transitions,
    /// scroll/drag timelines, or an `animator`.
    fn component_has_motion(&self, start: usize) -> Option<&'static str> {
        let mut seen: Vec<usize> = vec![start];
        let mut queue: Vec<usize> = vec![start];
        while let Some(comp) = queue.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            let Some(info) = self.components.get(comp) else {
                continue;
            };
            if info.animator.is_some() {
                return Some("an `animator`");
            }
            if let Some(kind) = self.nodes_have_motion(&info.view, &mut seen, &mut queue) {
                return Some(kind);
            }
        }
        None
    }

    fn nodes_have_motion(
        &self,
        nodes: &[ViewNode],
        seen: &mut Vec<usize>,
        queue: &mut Vec<usize>,
    ) -> Option<&'static str> {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    if element.animation.is_some() || !element.joins.is_empty() {
                        return Some("`animation=`");
                    }
                    if element.enter_animation.is_some() {
                        return Some("`-primer-enter-animation=`");
                    }
                    if element.exit_animation.is_some() || !element.exit_joins.is_empty() {
                        return Some("`-primer-exit-animation=`");
                    }
                    if element.scroll_timeline.is_some() {
                        return Some("`scroll-timeline=`");
                    }
                    if element.drag_timeline.is_some() {
                        return Some("`-primer-drag-timeline=`");
                    }
                    if self.meter.each(&element.attributes).any(|attr| attr.name.text == words::TRANSITION) {
                        return Some("`transition=`");
                    }
                    if let Some(svg) = &element.svg
                        && self.svg_parts_have_motion(&svg.parts)
                    {
                        return Some("`animation=`");
                    }
                    if let Some(canvas) = &element.canvas {
                        for input in self.meter.each(&canvas.inputs) {
                            if let CanvasInputValue::Component(target) = input.value {
                                self.meter.charge(seen.len());
                                if !seen.contains(&target.0) { // unmetered: charged above
                                    seen.push(target.0);
                                    queue.push(target.0);
                                }
                            }
                        }
                    }
                    if let Some(kind) = self.nodes_have_motion(&element.children, seen, queue) {
                        return Some(kind);
                    }
                }
                ViewNode::Use(used) => {
                    if self.meter.each(&used.attributes).any(|attr| attr.name.text == words::TRANSITION) {
                        return Some("`transition=`");
                    }
                    self.meter.charge(seen.len());
                    if !seen.contains(&used.component.0) { // unmetered: charged above
                        seen.push(used.component.0);
                        queue.push(used.component.0);
                    }
                    if let Some(kind) = self.nodes_have_motion(&used.children, seen, queue) {
                        return Some(kind);
                    }
                    for slot_fill in self.meter.each(&used.named_slots) {
                        if let Some(kind) = self.nodes_have_motion(&slot_fill.nodes, seen, queue) {
                            return Some(kind);
                        }
                    }
                }
                ViewNode::For(for_decl) => {
                    if for_decl.inline {
                        if let Some(kind) = self.nodes_have_motion(&for_decl.body, seen, queue) {
                            return Some(kind);
                        }
                    } else {
                        if self.meter.each(&for_decl.row.attributes).any(|attr| attr.name.text == words::TRANSITION) {
                            return Some("`transition=`");
                        }
                        self.meter.charge(seen.len());
                        if !seen.contains(&for_decl.row.component.0) { // unmetered: charged above
                            seen.push(for_decl.row.component.0);
                            queue.push(for_decl.row.component.0);
                        }
                        if let Some(kind) = self.nodes_have_motion(&for_decl.row.children, seen, queue) {
                            return Some(kind);
                        }
                        for slot_fill in self.meter.each(&for_decl.row.named_slots) {
                            if let Some(kind) = self.nodes_have_motion(&slot_fill.nodes, seen, queue) {
                                return Some(kind);
                            }
                        }
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    if let Some(kind) = self.nodes_have_motion(core::slice::from_ref(then.as_ref()), seen, queue) {
                        return Some(kind);
                    }
                    if let Some(otherwise) = otherwise
                        && let Some(kind) = self.nodes_have_motion(core::slice::from_ref(otherwise.as_ref()), seen, queue)
                    {
                        return Some(kind);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        if let Some(kind) = self.nodes_have_motion(core::slice::from_ref(&case.shows), seen, queue) {
                            return Some(kind);
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    if let Some(kind) = self.nodes_have_motion(fallback, seen, queue) {
                        return Some(kind);
                    }
                }
            }
        }
        None
    }

    fn svg_parts_have_motion(&self, parts: &[ElementDecl]) -> bool {
        for part in self.meter.each(parts) {
            if part.animation.is_some()
                || part.exit_animation.is_some()
                || !part.joins.is_empty()
                || !part.exit_joins.is_empty()
            {
                return true;
            }
            if let Some(svg_part) = &part.part
                && self.svg_parts_have_motion(&svg_part.parts)
            {
                return true;
            }
        }
        false
    }

    /// Refuses each component used inside itself, straight or through
    /// another, where the use that closes the loop is written
    /// (`view.uses_itself`). It walks one graph ([`graph::walk`]) of which
    /// component holds which: each use, the rows of the root's stack among
    /// them. The root is walked first, so a loop through it closes at a use
    /// of it. A program with no use spends nothing here.
    fn uses_itself(&mut self) {
        if self.uses.is_empty() {
            return;
        }
        let count = self.components.len();
        let root = self.root;
        // The root is node 0, and each component before it one further on.
        let node = |component: usize| match component.cmp(&root) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Less => component.saturating_add(1),
            std::cmp::Ordering::Greater => component,
        };
        let mut edges: Vec<Vec<Edge>> = vec![Vec::new(); count]; // unmetered: one list for each node, each charged by the walk
        for (holder, edge) in self.meter.each(&self.uses) {
            if let Some(out) = edges.get_mut(node(*holder)) {
                out.push(Edge { to: node(edge.to), at: edge.at });
            }
        }
        let walked = graph::walk(&edges, self.meter);
        // The component at each node, for a message.
        let component = |at: usize| match at {
            0 => root,
            _ if at <= root => at.saturating_sub(1),
            _ => at,
        };
        for (from, edge) in self.meter.each(walked.loops) {
            let (holder, used) = (component(from), component(edge.to));
            let name = |checker: &Self, component: usize| checker.components.get(component).map_or(String::new(), |info| info.syntax.name.text.clone());
            let (holder_name, used_name) = (name(self, holder), name(self, used));
            let message = if used == root {
                format!("`{used_name}` is the root, which draws the stack, so a use of it here would hold itself without end")
            } else if holder == used {
                format!("`{used_name}` is used in its own view, so it would hold itself without end")
            } else {
                format!("`{used_name}` holds `{holder_name}`, so this use of `{used_name}` inside `{holder_name}` would hold itself without end")
            };
            let file = self.site_file(Site::Component(holder));
            self.refuse(file, edge.at, ids::VIEW_USES_ITSELF, message, ids::VIEW_USES_ITSELF.remedy());
        }
    }

    /// Refuses `-primer-exit-animation=` on an element that can never leave: not
    /// inside any `if` or `match`, and not at the root of a component used by
    /// another component's view (a `use` or a `for` row).
    fn check_exit_placements(&mut self) {
        self.meter.charge(self.components.len());
        let mut used_components = vec![false; self.components.len()]; // unmetered: charged above
        for &(holder, ref edge) in self.meter.each(&self.uses) {
            if self.table.is_none() || holder != self.root {
                if let Some(slot) = used_components.get_mut(edge.to) {
                    *slot = true;
                }
            }
        }
        let conditional_children = self.conditional_children_components();
        let mut bad: Vec<(usize, Span, String)> = Vec::new();
        for (index, info) in self.meter.each(self.components.iter().enumerate()) {
            let used_root = used_components.get(index).copied().unwrap_or(false);
            self.exit_placements_in(info.file, &info.view, false, used_root, &conditional_children, &mut bad);
        }
        for (file, at, tag) in self.meter.each(bad) {
            let message = format!(
                "`{}=` is on a `{tag}` that cannot leave: put it on an element inside an `{}`, `{}` or `{}`, or at the root of a used non-route component; for route enter/exit choreography use `{}=\"{}\"`",
                words::EXIT_ANIMATION,
                words::IF,
                words::MATCH,
                words::FOR,
                words::ANIMATION_TIMELINE,
                words::PRESENTATION_TIMELINE,
            );
            self.refuse(file, at, ids::EXIT_ANIMATION_PLACE, message, ids::EXIT_ANIMATION_PLACE.remedy());
        }
    }

    /// Refuses `animation-timeline="-primer-presentation"` outside components
    /// reachable from a `"custom"` or `"fade"` route, and refuses
    /// `animation-timeline="-primer-presentation-cover"` outside components
    /// reachable from any route in a stack that presents a `"custom"` or `"fade"` route.
    fn check_presentation_timelines(&mut self) {
        self.meter.charge(self.components.len().saturating_mul(2));
        let mut reachable_pres = vec![false; self.components.len()]; // unmetered: charged above
        let mut reachable_cover = vec![false; self.components.len()]; // unmetered: charged above
        let mut worklist_pres: Vec<usize> = Vec::new();
        let mut worklist_cover: Vec<usize> = Vec::new();
        if let Some(table) = self.table.as_ref() {
            let mut has_custom_or_fade = false;
            for row in self.meter.each(table.rows.iter().flatten()) {
                if matches!(row.presentation, crate::checked::Presentation::Custom | crate::checked::Presentation::Fade) {
                    has_custom_or_fade = true;
                    if let Some(slot) = reachable_pres.get_mut(row.component)
                        && !*slot
                    {
                        *slot = true;
                        worklist_pres.push(row.component);
                    }
                }
            }
            if has_custom_or_fade {
                for row in self.meter.each(table.rows.iter().flatten()) {
                    if let Some(slot) = reachable_cover.get_mut(row.component)
                        && !*slot
                    {
                        *slot = true;
                        worklist_cover.push(row.component);
                    }
                }
            }
        }
        while let Some(comp) = worklist_pres.pop() {
            self.meter.charge(1);
            for &(holder, ref edge) in self.meter.each(&self.uses) {
                if holder == comp
                    && let Some(slot) = reachable_pres.get_mut(edge.to)
                    && !*slot
                {
                    *slot = true;
                    worklist_pres.push(edge.to);
                }
            }
        }
        while let Some(comp) = worklist_cover.pop() {
            self.meter.charge(1);
            for &(holder, ref edge) in self.meter.each(&self.uses) {
                if holder == comp
                    && let Some(slot) = reachable_cover.get_mut(edge.to)
                    && !*slot
                {
                    *slot = true;
                    worklist_cover.push(edge.to);
                }
            }
        }
        let mut bad_pres: Vec<(usize, Span)> = Vec::new();
        let mut bad_cover: Vec<(usize, Span)> = Vec::new();
        for (index, info) in self.meter.each(self.components.iter().enumerate()) {
            let allow_pres = reachable_pres.get(index).copied().unwrap_or(false);
            let allow_cover = reachable_cover.get(index).copied().unwrap_or(false);
            if allow_pres && allow_cover {
                continue;
            }
            self.collect_presentation_timelines_in(info.file, &info.view, allow_pres, allow_cover, &mut bad_pres, &mut bad_cover);
        }
        for (file, at) in self.meter.each(bad_pres) {
            let message = format!(
                "`{}=\"{}\"` can only be used inside a route presented with `{}=\"{}\"` or `\"{}\"` (or a component used by one)",
                words::ANIMATION_TIMELINE,
                words::PRESENTATION_TIMELINE,
                words::PRESENTATION,
                words::CUSTOM,
                words::FADE,
            );
            self.refuse(file, at, ids::ANIMATION_TIMELINE_UNKNOWN, message, ids::ANIMATION_TIMELINE_UNKNOWN.remedy());
        }
        for (file, at) in self.meter.each(bad_cover) {
            let message = format!(
                "`{}=\"{}\"` can only be used inside a route in a stack that presents a `{}=\"{}\"` or `\"{}\"` route (or a component used by one)",
                words::ANIMATION_TIMELINE,
                words::PRESENTATION_COVER_TIMELINE,
                words::PRESENTATION,
                words::CUSTOM,
                words::FADE,
            );
            self.refuse(file, at, ids::ANIMATION_TIMELINE_UNKNOWN, message, ids::ANIMATION_TIMELINE_UNKNOWN.remedy());
        }
    }

    fn collect_presentation_timelines_in(
        &self,
        file: usize,
        nodes: &[ViewNode],
        allow_pres: bool,
        allow_cover: bool,
        bad_pres: &mut Vec<(usize, Span)>,
        bad_cover: &mut Vec<(usize, Span)>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(el) => {
                    if let Some(anim) = &el.animation
                        && let Some(follow) = &anim.follow
                    {
                        if !allow_pres && follow.axis == crate::checked::FollowAxis::Presentation {
                            bad_pres.push((file, follow.span));
                        } else if !allow_cover && follow.axis == crate::checked::FollowAxis::PresentationCover {
                            bad_cover.push((file, follow.span));
                        }
                    }
                    if let Some(svg) = &el.svg {
                        self.collect_presentation_timelines_in_parts(file, &svg.parts, allow_pres, allow_cover, bad_pres, bad_cover);
                    }
                    self.collect_presentation_timelines_in(file, &el.children, allow_pres, allow_cover, bad_pres, bad_cover);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_presentation_timelines_in(file, core::slice::from_ref(then.as_ref()), allow_pres, allow_cover, bad_pres, bad_cover);
                    if let Some(other) = otherwise {
                        self.collect_presentation_timelines_in(file, core::slice::from_ref(other.as_ref()), allow_pres, allow_cover, bad_pres, bad_cover);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_presentation_timelines_in(file, core::slice::from_ref(&case.shows), allow_pres, allow_cover, bad_pres, bad_cover);
                    }
                }
                ViewNode::Use(used) => {
                    if !used.children.is_empty() {
                        self.collect_presentation_timelines_in(file, &used.children, allow_pres, allow_cover, bad_pres, bad_cover);
                    }
                    for slot_fill in self.meter.each(&used.named_slots) {
                        if !slot_fill.nodes.is_empty() {
                            self.collect_presentation_timelines_in(file, &slot_fill.nodes, allow_pres, allow_cover, bad_pres, bad_cover);
                        }
                    }
                }
                ViewNode::For(rows) => {
                    if rows.inline {
                        self.collect_presentation_timelines_in(file, &rows.body, allow_pres, allow_cover, bad_pres, bad_cover);
                    } else {
                        if !rows.row.children.is_empty() {
                            self.collect_presentation_timelines_in(file, &rows.row.children, allow_pres, allow_cover, bad_pres, bad_cover);
                        }
                        for slot_fill in self.meter.each(&rows.row.named_slots) {
                            if !slot_fill.nodes.is_empty() {
                                self.collect_presentation_timelines_in(file, &slot_fill.nodes, allow_pres, allow_cover, bad_pres, bad_cover);
                            }
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    if !fallback.is_empty() {
                        self.collect_presentation_timelines_in(file, fallback, allow_pres, allow_cover, bad_pres, bad_cover);
                    }
                }
            }
        }
    }

    fn collect_presentation_timelines_in_parts(
        &self,
        file: usize,
        parts: &[crate::checked::ElementDecl],
        allow_pres: bool,
        allow_cover: bool,
        bad_pres: &mut Vec<(usize, Span)>,
        bad_cover: &mut Vec<(usize, Span)>,
    ) {
        for part in self.meter.each(parts) {
            if let Some(anim) = &part.animation
                && let Some(follow) = &anim.follow
            {
                if !allow_pres && follow.axis == crate::checked::FollowAxis::Presentation {
                    bad_pres.push((file, follow.span));
                } else if !allow_cover && follow.axis == crate::checked::FollowAxis::PresentationCover {
                    bad_cover.push((file, follow.span));
                }
            }
            if let Some(drawn) = &part.part {
                self.collect_presentation_timelines_in_parts(file, &drawn.parts, allow_pres, allow_cover, bad_pres, bad_cover);
            }
        }
    }

    /// Post-view slot checks across all components:
    /// 1. Refuses a top-level `for` passed into a slotted component whose
    ///    `children` sits directly inside a `stack` (`for.in_stack`).
    /// 2. Refuses a use of a slotted component whose unlabeled button relies on
    ///    `children` when the passed content supplies no accessible name
    ///    (`button.unnamed`).
    fn check_slot_uses(&mut self) {
        self.check_transferable_slot_forwards();
        let mut called_components: HashSet<usize> = HashSet::new();
        let mut routed_components: HashSet<usize> = HashSet::new();
        for &(holder, ref edge) in self.meter.each(&self.uses) {
            if self.table.is_some() && holder == self.root {
                routed_components.insert(edge.to);
            } else {
                called_components.insert(edge.to);
            }
        }
        let mut stack_fors: Vec<(usize, Span)> = Vec::new();
        let mut seen_stack_fors: HashSet<(usize, Span)> = HashSet::new();
        let mut unnamed_uses: Vec<(usize, Span, String, Option<String>)> = Vec::new();
        let mut unnamed_direct: Vec<(usize, Span, String)> = Vec::new();
        let mut blamed_sites: HashSet<(usize, Span)> = HashSet::new();
        for (idx, info) in self.meter.each(self.components.iter().enumerate()) {
            let is_slotted = info.slot.is_some() || !info.named_slots.is_empty();
            let is_routed = routed_components.contains(&idx);
            if is_routed {
                // Components presented directly by the router render with no
                // passed slot fills (emission finalizes them with empty slots).
                let route_env = SlotCheckEnv {
                    parent: None,
                    fills: std::collections::BTreeMap::new(),
                    abstract_unbound: false,
                    use_site: None,
                };
                let mut visiting = vec![idx];
                self.check_slot_uses_in_nodes(
                    info.file,
                    &info.view,
                    false,
                    &route_env,
                    &mut visiting,
                    &mut blamed_sites,
                    &mut unnamed_uses,
                    &mut unnamed_direct,
                    &mut seen_stack_fors,
                    &mut stack_fors,
                );
            } else if !is_slotted || !called_components.contains(&idx) {
                let root_env = SlotCheckEnv {
                    parent: None,
                    fills: std::collections::BTreeMap::new(),
                    abstract_unbound: is_slotted,
                    use_site: None,
                };
                let mut visiting = vec![idx];
                self.check_slot_uses_in_nodes(
                    info.file,
                    &info.view,
                    false,
                    &root_env,
                    &mut visiting,
                    &mut blamed_sites,
                    &mut unnamed_uses,
                    &mut unnamed_direct,
                    &mut seen_stack_fors,
                    &mut stack_fors,
                );
            }
        }
        for (file, span) in self.meter.each(stack_fors) {
            let message = format!("this `{}` is in a `{}`, and its rows follow one another", words::FOR, words::STACK);
            self.refuse(file, for_word(span), ids::FOR_IN_STACK, message, ids::FOR_IN_STACK.remedy());
        }
        for (file, span, tag) in self.meter.each(unnamed_direct) {
            let label = format!("give the `{tag}` `{}=\"…\"`, the words a screen reader says", words::LABEL);
            let message = format!("this `{tag}` has no words: nothing shown in it has words, and a screen reader has nothing to say for it");
            let ways = vec![format!("put a `{}` with its words beneath the `{tag}`", words::TEXT), label];
            let fix = Remedy::one_of(Written::ButtonUnnamed, "", &ways, ".");
            self.refuse(file, span, ids::BUTTON_UNNAMED, message, fix);
        }
        for (file, span, name, picture) in self.meter.each(unnamed_uses) {
            let label = format!("give the button in `{name}` `{}=\"…\"`, the words a screen reader says", words::LABEL);
            let (message, ways) = match picture {
                Some(picture) => (
                    format!(
                        "`{name}` puts `{}` inside an unlabeled button, and nothing passed to it has words for a screen reader",
                        words::CHILDREN
                    ),
                    vec![label, format!("give the `{picture}` passed to `{name}` `{}=\"…\"`", words::LABEL)],
                ),
                None => (
                    format!(
                        "`{name}` puts `{}` inside an unlabeled button, and nothing passed to it has words for a screen reader",
                        words::CHILDREN
                    ),
                    vec![format!("put a `{}` with its words beneath `{name}`", words::TEXT), label],
                ),
            };
            let fix = Remedy::one_of(Written::ButtonUnnamedUse, "", &ways, ".");
            self.refuse(file, span, ids::BUTTON_UNNAMED, message, fix);
        }
    }

    /// Whether `used.component` visibly renders `target_slot` outside nested
    /// buttons/images and outside overridden fallbacks, given `used`'s concrete
    /// slot fills evaluated in `caller_env`.
    fn use_renders_slot_in_env(
        &self,
        used: &UseDecl,
        target_slot: Option<&str>,
        caller_env: Option<&SlotCheckEnv<'_>>,
        depth: usize,
    ) -> bool {
        if depth > 16 || self.meter.out() {
            return false;
        }
        let Some(target) = self.components.get(used.component.0) else {
            return false;
        };
        let mut fills: std::collections::BTreeMap<Option<String>, &[ViewNode]> = std::collections::BTreeMap::new();
        if !used.children.is_empty() && self.nodes_survive_env(&used.children, caller_env, depth.saturating_add(1)) {
            fills.insert(None, used.children.as_slice());
        }
        for sf in self.meter.each(&used.named_slots) {
            if !sf.nodes.is_empty() && self.nodes_survive_env(&sf.nodes, caller_env, depth.saturating_add(1)) {
                fills.insert(Some(sf.name.text.clone()), sf.nodes.as_slice());
            }
        }
        let child_env = SlotCheckEnv {
            parent: caller_env,
            fills,
            abstract_unbound: false,
            use_site: None,
        };
        let want = target_slot.map(str::to_owned);
        self.nodes_render_slot_in_env(&target.view, &want, &child_env, depth.saturating_add(1))
    }

    fn nodes_render_slot_in_env(
        &self,
        nodes: &[ViewNode],
        target_slot: &Option<String>,
        env: &SlotCheckEnv<'_>,
        depth: usize,
    ) -> bool {
        if depth > 16 || self.meter.out() {
            return false;
        }
        for node in self.meter.each(nodes) {
            let found = match node {
                ViewNode::Element(el) => {
                    !el.hides_children_from_button()
                        && self.nodes_render_slot_in_env(&el.children, target_slot, env, depth.saturating_add(1))
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), depth.saturating_add(1));
                    if let Some(val) = out::eval_slot_bool(condition, &lookup, Some(self.meter), depth.saturating_add(1)) {
                        if val {
                            self.nodes_render_slot_in_env(core::slice::from_ref(then.as_ref()), target_slot, env, depth.saturating_add(1))
                        } else {
                            otherwise
                                .as_deref()
                                .is_some_and(|s| self.nodes_render_slot_in_env(core::slice::from_ref(s), target_slot, env, depth.saturating_add(1)))
                        }
                    } else {
                        self.nodes_render_slot_in_env(core::slice::from_ref(then.as_ref()), target_slot, env, depth.saturating_add(1))
                            || otherwise
                                .as_deref()
                                .is_some_and(|s| self.nodes_render_slot_in_env(core::slice::from_ref(s), target_slot, env, depth.saturating_add(1)))
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), depth.saturating_add(1));
                    let reachable = out::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), depth.saturating_add(1));
                    self.meter
                        .each(cases.iter().enumerate())
                        .any(|(i, c)| reachable.contains(i) && self.nodes_render_slot_in_env(core::slice::from_ref(&c.shows), target_slot, env, depth.saturating_add(1)))
                }
                ViewNode::Use(used) => {
                    (!used.children.is_empty()
                        && self.use_renders_slot_in_env(used, None, Some(env), depth.saturating_add(1))
                        && self.nodes_render_slot_in_env(&used.children, target_slot, env, depth.saturating_add(1)))
                        || self.meter.each(&used.named_slots).any(|sf| {
                            !sf.nodes.is_empty()
                                && self.use_renders_slot_in_env(used, Some(sf.name.text.as_str()), Some(env), depth.saturating_add(1))
                                && self.nodes_render_slot_in_env(&sf.nodes, target_slot, env, depth.saturating_add(1))
                        })
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.nodes_render_slot_in_env(&row.body, target_slot, env, depth.saturating_add(1))
                    } else {
                        (!row.row.children.is_empty()
                            && self.use_renders_slot_in_env(&row.row, None, Some(env), depth.saturating_add(1))
                            && self.nodes_render_slot_in_env(&row.row.children, target_slot, env, depth.saturating_add(1)))
                            || self.meter.each(&row.row.named_slots).any(|sf| {
                                !sf.nodes.is_empty()
                                    && self.use_renders_slot_in_env(&row.row, Some(sf.name.text.as_str()), Some(env), depth.saturating_add(1))
                                    && self.nodes_render_slot_in_env(&sf.nodes, target_slot, env, depth.saturating_add(1))
                            })
                    }
                }
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if &key == target_slot {
                        true
                    } else if env.fills.contains_key(&key) {
                        false
                    } else {
                        self.nodes_render_slot_in_env(fallback, target_slot, env, depth.saturating_add(1))
                    }
                }
            };
            if found {
                return true;
            }
        }
        false
    }

    /// Refuses any `transferable` component that forwards `children` into a
    /// named slot or into a receiver that uses named slots, `children`
    /// fallbacks, or `has_slot`, because preserving `transferable` identity
    /// cannot specialize per call site.
    fn check_transferable_slot_forwards(&mut self) {
        let count = self.components.len();
        self.meter.charge(count);
        let mut enhanced = vec![false; count]; // unmetered: charged above
        let mut forward_uses: Vec<Vec<(usize, Span, usize, bool)>> = vec![Vec::new(); count]; // unmetered: charged above
        for (index, info) in self.meter.each(self.components.iter().enumerate()) {
            let direct = info.uses_has_slot || self.meter.each(&info.slots).any(|s| s.name.is_some() || s.has_fallback);
            if direct
                && let Some(slot) = enhanced.get_mut(index)
            {
                *slot = true;
            }
            let mut edges = Vec::new();
            self.scan_children_forward_uses(info.file, &info.view, &mut edges);
            if let Some(slot) = forward_uses.get_mut(index) {
                *slot = edges;
            }
        }
        for _ in self.meter.each(0..count) {
            let mut changed = false;
            for (index, edges) in self.meter.each(forward_uses.iter().enumerate()) {
                if enhanced.get(index).copied().unwrap_or(false) {
                    continue;
                }
                let becomes = self.meter.each(edges).any(|(_, _, target, via_named)| {
                    *via_named || enhanced.get(*target).copied().unwrap_or(false)
                });
                if becomes
                    && let Some(slot) = enhanced.get_mut(index)
                {
                    *slot = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut refusals: Vec<(usize, Span, String, String)> = Vec::new();
        for (index, info) in self.meter.each(self.components.iter().enumerate()) {
            if info.syntax.transferable.is_none() {
                continue;
            }
            if let Some(edges) = forward_uses.get(index) {
                for &(file, span, target, via_named) in self.meter.each(edges) {
                    if via_named || enhanced.get(target).copied().unwrap_or(false) {
                        let comp_name = info.syntax.name.text.clone();
                        let target_name = self.components.get(target).map_or_else(String::new, |t| t.syntax.name.text.clone());
                        refusals.push((file, span, comp_name, target_name));
                    }
                }
            }
        }
        for (file, span, comp_name, target_name) in self.meter.each(refusals) {
            let message = format!(
                "`{comp_name}` is `{}`, so it can't forward `{}` into `{target_name}`'s named slots or fallbacks",
                words::TRANSFERABLE,
                words::CHILDREN
            );
            self.refuse(file, span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
        }
    }

    fn scan_children_forward_uses(
        &self,
        file: usize,
        nodes: &[ViewNode],
        out: &mut Vec<(usize, Span, usize, bool)>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(el) => self.scan_children_forward_uses(file, &el.children, out),
                ViewNode::If { then, otherwise, .. } => {
                    self.scan_children_forward_uses(file, core::slice::from_ref(then.as_ref()), out);
                    if let Some(side) = otherwise {
                        self.scan_children_forward_uses(file, core::slice::from_ref(side.as_ref()), out);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.scan_children_forward_uses(file, core::slice::from_ref(&case.shows), out);
                    }
                }
                ViewNode::Use(used) => {
                    let named_fwd = self
                        .meter
                        .each(&used.named_slots)
                        .any(|sf| self.view_nodes_have_children(&sf.nodes));
                    if named_fwd {
                        out.push((file, used.name.span, used.component.0, true));
                    } else if self.view_nodes_have_children(&used.children) {
                        out.push((file, used.name.span, used.component.0, false));
                    }
                    self.scan_children_forward_uses(file, &used.children, out);
                    for sf in self.meter.each(&used.named_slots) {
                        self.scan_children_forward_uses(file, &sf.nodes, out);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.scan_children_forward_uses(file, &row.body, out);
                    } else {
                        let named_fwd = self
                            .meter
                            .each(&row.row.named_slots)
                            .any(|sf| self.view_nodes_have_children(&sf.nodes));
                        if named_fwd {
                            out.push((file, row.row.name.span, row.row.component.0, true));
                        } else if self.view_nodes_have_children(&row.row.children) {
                            out.push((file, row.row.name.span, row.row.component.0, false));
                        }
                        self.scan_children_forward_uses(file, &row.row.children, out);
                        for sf in self.meter.each(&row.row.named_slots) {
                            self.scan_children_forward_uses(file, &sf.nodes, out);
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => self.scan_children_forward_uses(file, fallback, out),
            }
        }
    }

    fn view_nodes_have_children(&self, nodes: &[ViewNode]) -> bool {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Children { .. } => return true,
                ViewNode::Element(el) => {
                    if self.view_nodes_have_children(&el.children) {
                        return true;
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    if self.view_nodes_have_children(core::slice::from_ref(then.as_ref()))
                        || otherwise.as_ref().is_some_and(|s| self.view_nodes_have_children(core::slice::from_ref(s.as_ref())))
                    {
                        return true;
                    }
                }
                ViewNode::Match { cases, .. } => {
                    if self.meter.each(cases).any(|c| self.view_nodes_have_children(core::slice::from_ref(&c.shows))) {
                        return true;
                    }
                }
                ViewNode::Use(used) => {
                    if self.view_nodes_have_children(&used.children)
                        || self.meter.each(&used.named_slots).any(|sf| self.view_nodes_have_children(&sf.nodes))
                    {
                        return true;
                    }
                }
                ViewNode::For(row) => {
                    let has = if row.inline {
                        self.view_nodes_have_children(&row.body)
                    } else {
                        self.view_nodes_have_children(&row.row.children)
                            || self.meter.each(&row.row.named_slots).any(|sf| self.view_nodes_have_children(&sf.nodes))
                    };
                    if has {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Top-down concrete evaluation of both `button.unnamed` and `for.in_stack`
    /// across slotted uses, fallbacks, and multi-level slot forwarding.
    #[allow(clippy::too_many_arguments)]
    fn check_slot_uses_in_nodes<'b>(
        &self,
        file: usize,
        nodes: &'b [ViewNode],
        in_stack: bool,
        env: &SlotCheckEnv<'b>,
        visiting: &mut Vec<usize>,
        blamed_sites: &mut HashSet<(usize, Span)>,
        unnamed_uses: &mut Vec<(usize, Span, String, Option<String>)>,
        unnamed_direct: &mut Vec<(usize, Span, String)>,
        seen_stack_fors: &mut HashSet<(usize, Span)>,
        stack_fors: &mut Vec<(usize, Span)>,
    ) {
        if self.meter.out() {
            return;
        }
        let renders = |used: &UseDecl, slot: Option<&str>| self.use_renders_slot_in_env(used, slot, Some(env), 0);
        let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), 0);
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(el) => {
                    let branch_eval = crate::emit::semantics::BranchEval {
                        lookup: &lookup,
                        pruned_any: core::cell::Cell::new(false),
                    };
                    if (env.use_site.is_some() || !env.abstract_unbound)
                        && let Some(slot_list) = crate::emit::semantics::button_direct_name_slots(self.meter, el, &renders, Some(&branch_eval))
                        && !self.slots_provide_name_in_env(&slot_list, env, 0)
                    {
                        if let Some(blame) = self.slots_blame_in_env(&slot_list, env, 0) {
                            if blamed_sites.insert((blame.0, blame.1)) {
                                let picture = self.slots_first_picture_in_env(&slot_list, env, 0);
                                self.meter.charge(blame.2.len().saturating_add(picture.as_ref().map_or(0, String::len)));
                                unnamed_uses.push((blame.0, blame.1, blame.2.to_owned(), picture));
                            }
                        } else if blamed_sites.insert((file, el.tag.span)) {
                            self.meter.charge(el.tag.text.len().saturating_add(1));
                            unnamed_direct.push((file, el.tag.span, el.tag.text.clone()));
                        }
                    }
                    self.check_slot_uses_in_nodes(
                        file,
                        &el.children,
                        el.tag.text == words::STACK,
                        env,
                        visiting,
                        blamed_sites,
                        unnamed_uses,
                        unnamed_direct,
                        seen_stack_fors,
                        stack_fors,
                    );
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    match out::eval_slot_bool(condition, &lookup, Some(self.meter), 0) {
                        Some(true) => {
                            self.check_slot_uses_in_nodes(
                                file,
                                core::slice::from_ref(then.as_ref()),
                                in_stack,
                                env,
                                visiting,
                                blamed_sites,
                                unnamed_uses,
                                unnamed_direct,
                                seen_stack_fors,
                                stack_fors,
                            );
                        }
                        Some(false) => {
                            if let Some(side) = otherwise {
                                self.check_slot_uses_in_nodes(
                                    file,
                                    core::slice::from_ref(side.as_ref()),
                                    in_stack,
                                    env,
                                    visiting,
                                    blamed_sites,
                                    unnamed_uses,
                                    unnamed_direct,
                                    seen_stack_fors,
                                    stack_fors,
                                );
                            }
                        }
                        None => {
                            self.check_slot_uses_in_nodes(
                                file,
                                core::slice::from_ref(then.as_ref()),
                                in_stack,
                                env,
                                visiting,
                                blamed_sites,
                                unnamed_uses,
                                unnamed_direct,
                                seen_stack_fors,
                                stack_fors,
                            );
                            if let Some(side) = otherwise {
                                self.check_slot_uses_in_nodes(
                                    file,
                                    core::slice::from_ref(side.as_ref()),
                                    in_stack,
                                    env,
                                    visiting,
                                    blamed_sites,
                                    unnamed_uses,
                                    unnamed_direct,
                                    seen_stack_fors,
                                    stack_fors,
                                );
                            }
                        }
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let reachable = out::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), 0);
                    for (idx, case) in self.meter.each(cases.iter().enumerate()) {
                        if reachable.contains(idx) {
                            self.check_slot_uses_in_nodes(
                                file,
                                core::slice::from_ref(&case.shows),
                                in_stack,
                                env,
                                visiting,
                                blamed_sites,
                                unnamed_uses,
                                unnamed_direct,
                                seen_stack_fors,
                                stack_fors,
                            );
                        }
                    }
                }
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if let Some(&caller_nodes) = env.fills.get(&key)
                        && self.nodes_survive_env(caller_nodes, env.parent, 0)
                    {
                        if in_stack && let Some(parent_env) = env.parent {
                            let caller_file = env.use_site.map_or(file, |(f, _, _)| f);
                            self.check_stack_fors_in_root(
                                caller_file,
                                caller_nodes,
                                parent_env,
                                0,
                                seen_stack_fors,
                                stack_fors,
                            );
                        }
                    } else if !fallback.is_empty() {
                        self.check_slot_uses_in_nodes(
                            file,
                            fallback,
                            in_stack,
                            env,
                            visiting,
                            blamed_sites,
                            unnamed_uses,
                            unnamed_direct,
                            seen_stack_fors,
                            stack_fors,
                        );
                    }
                }
                ViewNode::Use(used) => {
                    self.check_slot_uses_on_use(
                        file,
                        used,
                        in_stack,
                        env,
                        visiting,
                        blamed_sites,
                        unnamed_uses,
                        unnamed_direct,
                        seen_stack_fors,
                        stack_fors,
                    );
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.check_slot_uses_in_nodes(
                            file,
                            &row.body,
                            false,
                            env,
                            visiting,
                            blamed_sites,
                            unnamed_uses,
                            unnamed_direct,
                            seen_stack_fors,
                            stack_fors,
                        );
                    } else {
                        self.check_slot_uses_on_use(
                            file,
                            &row.row,
                            false,
                            env,
                            visiting,
                            blamed_sites,
                            unnamed_uses,
                            unnamed_direct,
                            seen_stack_fors,
                            stack_fors,
                        );
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_slot_uses_on_use<'b>(
        &self,
        file: usize,
        used: &'b UseDecl,
        in_stack: bool,
        env: &SlotCheckEnv<'b>,
        visiting: &mut Vec<usize>,
        blamed_sites: &mut HashSet<(usize, Span)>,
        unnamed_uses: &mut Vec<(usize, Span, String, Option<String>)>,
        unnamed_direct: &mut Vec<(usize, Span, String)>,
        seen_stack_fors: &mut HashSet<(usize, Span)>,
        stack_fors: &mut Vec<(usize, Span)>,
    ) {
        if let Some(target) = self.components.get(used.component.0) {
            let target_slotted = target.slot.is_some() || !target.named_slots.is_empty();
            let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
            if (target_slotted || in_stack) && visiting.len() <= max_depth {
                let mut fills = std::collections::BTreeMap::new();
                if !used.children.is_empty() {
                    fills.insert(None, used.children.as_slice());
                }
                for sf in self.meter.each(&used.named_slots) {
                    if !sf.nodes.is_empty() {
                        fills.insert(Some(sf.name.text.clone()), sf.nodes.as_slice());
                    }
                }
                let child_env = SlotCheckEnv {
                    parent: Some(env),
                    fills,
                    abstract_unbound: false,
                    use_site: Some((file, used.name.span, used.name.text.as_str())),
                };
                if in_stack {
                    self.check_stack_fors_in_root(
                        target.file,
                        &target.view,
                        &child_env,
                        0,
                        seen_stack_fors,
                        stack_fors,
                    );
                }
                if target_slotted && !self.meter.each(visiting.iter()).any(|&c| c == used.component.0) {
                    visiting.push(used.component.0);
                    self.check_slot_uses_in_nodes(
                        target.file,
                        &target.view,
                        false,
                        &child_env,
                        visiting,
                        blamed_sites,
                        unnamed_uses,
                        unnamed_direct,
                        seen_stack_fors,
                        stack_fors,
                    );
                    visiting.pop();
                }
            }
        }
        self.check_slot_uses_in_nodes(
            file,
            &used.children,
            false,
            env,
            visiting,
            blamed_sites,
            unnamed_uses,
            unnamed_direct,
            seen_stack_fors,
            stack_fors,
        );
        for sf in self.meter.each(&used.named_slots) {
            self.check_slot_uses_in_nodes(
                file,
                &sf.nodes,
                false,
                env,
                visiting,
                blamed_sites,
                unnamed_uses,
                unnamed_direct,
                seen_stack_fors,
                stack_fors,
            );
        }
    }

    /// Concrete top-down check for `for.in_stack`: walks only root-level nodes
    /// (stopping at any layout `Element`) through `If`/`Match`, `Use` chains,
    /// and surviving `Children` fills/fallbacks in `env`.
    fn check_stack_fors_in_root(
        &self,
        file: usize,
        nodes: &[ViewNode],
        env: &SlotCheckEnv<'_>,
        depth: usize,
        seen_stack_fors: &mut HashSet<(usize, Span)>,
        stack_fors: &mut Vec<(usize, Span)>,
    ) {
        let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
        if depth > max_depth || self.meter.out() {
            return;
        }
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::For(row) => {
                    if seen_stack_fors.insert((file, row.span)) {
                        stack_fors.push((file, row.span));
                    }
                }
                ViewNode::Element(_) => {}
                ViewNode::If { condition, then, otherwise, .. } => {
                    let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), 0);
                    match out::eval_slot_bool(condition, &lookup, Some(self.meter), 0) {
                        Some(true) => {
                            self.check_stack_fors_in_root(file, core::slice::from_ref(then.as_ref()), env, depth, seen_stack_fors, stack_fors);
                        }
                        Some(false) => {
                            if let Some(side) = otherwise {
                                self.check_stack_fors_in_root(file, core::slice::from_ref(side.as_ref()), env, depth, seen_stack_fors, stack_fors);
                            }
                        }
                        None => {
                            self.check_stack_fors_in_root(file, core::slice::from_ref(then.as_ref()), env, depth, seen_stack_fors, stack_fors);
                            if let Some(side) = otherwise {
                                self.check_stack_fors_in_root(file, core::slice::from_ref(side.as_ref()), env, depth, seen_stack_fors, stack_fors);
                            }
                        }
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), 0);
                    let reachable = out::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), 0);
                    for (idx, case) in self.meter.each(cases.iter().enumerate()) {
                        if reachable.contains(idx) {
                            self.check_stack_fors_in_root(file, core::slice::from_ref(&case.shows), env, depth, seen_stack_fors, stack_fors);
                        }
                    }
                }
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if let Some(&caller_nodes) = env.fills.get(&key)
                        && self.nodes_survive_env(caller_nodes, env.parent, 0)
                    {
                        if let Some(parent_env) = env.parent {
                            let caller_file = env.use_site.map_or(file, |(f, _, _)| f);
                            self.check_stack_fors_in_root(caller_file, caller_nodes, parent_env, depth, seen_stack_fors, stack_fors);
                        }
                    } else if !fallback.is_empty() {
                        self.check_stack_fors_in_root(file, fallback, env, depth, seen_stack_fors, stack_fors);
                    }
                }
                ViewNode::Use(used) => {
                    if let Some(target) = self.components.get(used.component.0) {
                        let mut fills = std::collections::BTreeMap::new();
                        if !used.children.is_empty() {
                            fills.insert(None, used.children.as_slice());
                        }
                        for sf in self.meter.each(&used.named_slots) {
                            if !sf.nodes.is_empty() {
                                fills.insert(Some(sf.name.text.clone()), sf.nodes.as_slice());
                            }
                        }
                        let child_env = SlotCheckEnv {
                            parent: Some(env),
                            fills,
                            abstract_unbound: false,
                            use_site: Some((file, used.name.span, used.name.text.as_str())),
                        };
                        self.check_stack_fors_in_root(target.file, &target.view, &child_env, depth.saturating_add(1), seen_stack_fors, stack_fors);
                    }
                }
            }
        }
    }

    fn lookup_slot_in_env(&self, slot: &Option<String>, env: Option<&SlotCheckEnv<'_>>, depth: usize) -> Option<bool> {
        match env {
            Some(e) => {
                if let Some(&caller_nodes) = e.fills.get(slot) {
                    Some(self.nodes_survive_env(caller_nodes, e.parent, depth.saturating_add(1)))
                } else if e.abstract_unbound {
                    None
                } else {
                    Some(false)
                }
            }
            None => Some(false),
        }
    }

    fn nodes_survive_env(&self, nodes: &[ViewNode], env: Option<&SlotCheckEnv<'_>>, depth: usize) -> bool {
        if depth > 16 || self.meter.out() {
            return true;
        }
        let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, env, depth.saturating_add(1));
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Children { slot, fallback, .. } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if let Some(e) = env {
                        if let Some(&caller_nodes) = e.fills.get(&key) {
                            if self.nodes_survive_env(caller_nodes, e.parent, depth.saturating_add(1)) {
                                return true;
                            }
                        } else if e.abstract_unbound {
                            return true;
                        }
                    }
                    if self.nodes_survive_env(fallback, env, depth.saturating_add(1)) {
                        return true;
                    }
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    let alive = match out::eval_slot_bool(condition, &lookup, Some(self.meter), depth.saturating_add(1)) {
                        Some(true) => self.nodes_survive_env(core::slice::from_ref(then.as_ref()), env, depth.saturating_add(1)),
                        Some(false) => otherwise
                            .as_deref()
                            .is_some_and(|o| self.nodes_survive_env(core::slice::from_ref(o), env, depth.saturating_add(1))),
                        None => {
                            self.nodes_survive_env(core::slice::from_ref(then.as_ref()), env, depth.saturating_add(1))
                                || otherwise
                                    .as_deref()
                                    .is_some_and(|o| self.nodes_survive_env(core::slice::from_ref(o), env, depth.saturating_add(1)))
                        }
                    };
                    if alive {
                        return true;
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let reachable = out::reachable_slot_arms(arm, cases.len(), &lookup, Some(self.meter), depth.saturating_add(1));
                    let alive = self
                        .meter
                        .each(cases.iter().enumerate())
                        .any(|(i, c)| reachable.contains(i) && self.nodes_survive_env(core::slice::from_ref(&c.shows), env, depth.saturating_add(1)));
                    if alive {
                        return true;
                    }
                }
                ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::For(_) => {
                    return true;
                }
            }
        }
        false
    }

    fn slots_provide_name_in_env(
        &self,
        slot_list: &[(Option<String>, &[ViewNode])],
        env: &SlotCheckEnv<'_>,
        depth: usize,
    ) -> bool {
        if depth > 16 || self.meter.out() {
            return true;
        }
        for (slot_key, fallback) in self.meter.each(slot_list) {
            if let Some(&caller_nodes) = env.fills.get(slot_key)
                && self.nodes_survive_env(caller_nodes, env.parent, depth.saturating_add(1))
            {
                if self.nodes_provide_name_in_env(caller_nodes, env.parent, depth.saturating_add(1)) {
                    return true;
                }
            } else if (env.abstract_unbound && !env.fills.contains_key(slot_key))
                || (!fallback.is_empty()
                    && self.nodes_provide_name_in_env(fallback, Some(env), depth.saturating_add(1)))
            {
                return true;
            }
        }
        false
    }

    fn nodes_provide_name_in_env(
        &self,
        nodes: &[ViewNode],
        env: Option<&SlotCheckEnv<'_>>,
        depth: usize,
    ) -> bool {
        if nodes.is_empty() || depth > 16 || self.meter.out() {
            return false;
        }
        let renders = |used: &UseDecl, slot: Option<&str>| self.use_renders_slot_in_env(used, slot, env, depth.saturating_add(1));
        let lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, env, depth.saturating_add(1));
        let branch_eval = crate::emit::semantics::BranchEval {
            lookup: &lookup,
            pruned_any: core::cell::Cell::new(false),
        };
        let (has_own, slots) = crate::emit::semantics::nodes_direct_name_info(self.meter, nodes, &renders, Some(&branch_eval));
        if has_own {
            return true;
        }
        if slots.is_empty() {
            return false;
        }
        match env {
            Some(e) => self.slots_provide_name_in_env(&slots, e, depth.saturating_add(1)),
            None => self.meter.each(&slots).any(|(_, fb)| self.nodes_provide_name_in_env(fb, None, depth.saturating_add(1))),
        }
    }

    fn slots_blame_in_env<'b>(
        &self,
        slot_list: &[(Option<String>, &[ViewNode])],
        env: &SlotCheckEnv<'b>,
        depth: usize,
    ) -> Option<(usize, Span, &'b str)> {
        if depth > 16 || self.meter.out() {
            return env.use_site;
        }
        let parent_renders = |used: &UseDecl, slot: Option<&str>| self.use_renders_slot_in_env(used, slot, env.parent, depth.saturating_add(1));
        let own_renders = |used: &UseDecl, slot: Option<&str>| self.use_renders_slot_in_env(used, slot, Some(env), depth.saturating_add(1));
        let parent_lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, env.parent, depth.saturating_add(1));
        let own_lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), depth.saturating_add(1));
        let parent_eval = crate::emit::semantics::BranchEval {
            lookup: &parent_lookup,
            pruned_any: core::cell::Cell::new(false),
        };
        let own_eval = crate::emit::semantics::BranchEval {
            lookup: &own_lookup,
            pruned_any: core::cell::Cell::new(false),
        };
        for (slot_key, fallback) in self.meter.each(slot_list) {
            if let Some(&caller_nodes) = env.fills.get(slot_key) {
                let (_, parent_slots) = crate::emit::semantics::nodes_direct_name_info(self.meter, caller_nodes, &parent_renders, Some(&parent_eval));
                if !parent_slots.is_empty()
                    && let Some(parent) = env.parent
                    && let Some(blame) = self.slots_blame_in_env(&parent_slots, parent, depth.saturating_add(1))
                {
                    return Some(blame);
                }
            } else if !fallback.is_empty() {
                let (_, fb_slots) = crate::emit::semantics::nodes_direct_name_info(self.meter, fallback, &own_renders, Some(&own_eval));
                if !fb_slots.is_empty()
                    && let Some(blame) = self.slots_blame_in_env(&fb_slots, env, depth.saturating_add(1))
                {
                    return Some(blame);
                }
            }
        }
        env.use_site
    }

    fn slots_first_picture_in_env(
        &self,
        slot_list: &[(Option<String>, &[ViewNode])],
        env: &SlotCheckEnv<'_>,
        depth: usize,
    ) -> Option<String> {
        if depth > 16 || self.meter.out() {
            return None;
        }
        let parent_renders = |used: &UseDecl, slot: Option<&str>| self.use_renders_slot_in_env(used, slot, env.parent, depth.saturating_add(1));
        let own_renders = |used: &UseDecl, slot: Option<&str>| self.use_renders_slot_in_env(used, slot, Some(env), depth.saturating_add(1));
        let parent_lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, env.parent, depth.saturating_add(1));
        let own_lookup = |slot: &Option<String>| self.lookup_slot_in_env(slot, Some(env), depth.saturating_add(1));
        let parent_eval = crate::emit::semantics::BranchEval {
            lookup: &parent_lookup,
            pruned_any: core::cell::Cell::new(false),
        };
        let own_eval = crate::emit::semantics::BranchEval {
            lookup: &own_lookup,
            pruned_any: core::cell::Cell::new(false),
        };
        for (slot_key, fallback) in self.meter.each(slot_list) {
            if let Some(&caller_nodes) = env.fills.get(slot_key)
                && self.nodes_survive_env(caller_nodes, env.parent, depth.saturating_add(1))
            {
                if let Some(tag) = picture_tag(self.meter, caller_nodes) {
                    return Some(tag.to_owned());
                }
                if let Some(parent) = env.parent {
                    let (_, parent_slots) = crate::emit::semantics::nodes_direct_name_info(self.meter, caller_nodes, &parent_renders, Some(&parent_eval));
                    if !parent_slots.is_empty()
                        && let Some(tag) = self.slots_first_picture_in_env(&parent_slots, parent, depth.saturating_add(1))
                    {
                        return Some(tag);
                    }
                }
            } else if !fallback.is_empty() {
                if let Some(tag) = picture_tag(self.meter, fallback) {
                    return Some(tag.to_owned());
                }
                let (_, fb_slots) = crate::emit::semantics::nodes_direct_name_info(self.meter, fallback, &own_renders, Some(&own_eval));
                if !fb_slots.is_empty()
                    && let Some(tag) = self.slots_first_picture_in_env(&fb_slots, env, depth.saturating_add(1))
                {
                    return Some(tag);
                }
            }
        }
        None
    }

    /// Per-component set of slots (`None` = unnamed default, `Some(name)` = named
    /// slot) whose `children` placement can mount/drop conditionally (directly
    /// under `if`/`match`/`for`, or transitively forwarded into a component slot
    /// that conditionally mounts it).
    fn conditional_children_components(&self) -> Vec<std::collections::BTreeSet<Option<String>>> {
        let count = self.components.len();
        self.meter.charge(count);
        let mut cond: Vec<std::collections::BTreeSet<Option<String>>> = vec![std::collections::BTreeSet::new(); count]; // unmetered: charged above
        let mut forwards: Vec<Vec<(Option<String>, usize, Option<String>, bool)>> = vec![Vec::new(); count]; // unmetered: charged above
        for (index, info) in self.meter.each(self.components.iter().enumerate()) {
            let mut has_direct = std::collections::BTreeSet::new();
            let mut edges = Vec::new();
            self.scan_children_cond(&info.view, false, &mut has_direct, &mut edges);
            if let Some(slot) = cond.get_mut(index) {
                *slot = has_direct;
            }
            if let Some(slot) = forwards.get_mut(index) {
                *slot = edges;
            }
        }
        // Monotone fixed point over components & slots.
        for _ in self.meter.each(0..count) {
            let mut changed = false;
            for (index, edges) in self.meter.each(forwards.iter().enumerate()) {
                let mut to_add: Vec<Option<String>> = Vec::new();
                for (outer_slot, target, target_slot, in_branch) in self.meter.each(edges) {
                    if (*in_branch || cond.get(*target).is_some_and(|set| set.contains(target_slot)))
                        && cond.get(index).is_some_and(|set| !set.contains(outer_slot))
                    {
                        to_add.push(outer_slot.clone());
                    }
                }
                if !to_add.is_empty()
                    && let Some(slot) = cond.get_mut(index)
                {
                    for s in self.meter.each(to_add) {
                        if slot.insert(s) {
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        cond
    }

    fn scan_children_cond(
        &self,
        nodes: &[ViewNode],
        in_branch: bool,
        direct: &mut std::collections::BTreeSet<Option<String>>,
        forwards: &mut Vec<(Option<String>, usize, Option<String>, bool)>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => self.scan_children_cond(&element.children, in_branch, direct, forwards),
                ViewNode::If { condition, then, otherwise, .. } => {
                    let next_branch = in_branch || !is_compile_time_has_slot(self.meter, condition);
                    self.scan_children_cond(core::slice::from_ref(then.as_ref()), next_branch, direct, forwards);
                    if let Some(otherwise) = otherwise {
                        self.scan_children_cond(core::slice::from_ref(otherwise.as_ref()), next_branch, direct, forwards);
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let next_branch = in_branch || !is_compile_time_has_slot(self.meter, arm);
                    for case in self.meter.each(cases) {
                        self.scan_children_cond(core::slice::from_ref(&case.shows), next_branch, direct, forwards);
                    }
                }
                ViewNode::Use(used) => {
                    let mut default_slots = Vec::new();
                    self.collect_children_slots_with_branch(&used.children, in_branch, &mut default_slots);
                    for (outer_slot, branch) in self.meter.each(default_slots) {
                        forwards.push((outer_slot, used.component.0, None, branch));
                    }
                    self.scan_children_cond(&used.children, in_branch, direct, forwards);
                    for slot_fill in self.meter.each(&used.named_slots) {
                        let mut named = Vec::new();
                        self.collect_children_slots_with_branch(&slot_fill.nodes, in_branch, &mut named);
                        for (outer_slot, branch) in self.meter.each(named) {
                            forwards.push((outer_slot, used.component.0, Some(slot_fill.name.text.clone()), branch));
                        }
                        self.scan_children_cond(&slot_fill.nodes, in_branch, direct, forwards);
                    }
                }
                ViewNode::For(row) => {
                    let mut in_for_slots = Vec::new();
                    if row.inline {
                        self.collect_children_slots_with_branch(&row.body, true, &mut in_for_slots);
                    } else {
                        self.collect_children_slots_with_branch(&row.row.children, true, &mut in_for_slots);
                        for slot_fill in self.meter.each(&row.row.named_slots) {
                            self.collect_children_slots_with_branch(&slot_fill.nodes, true, &mut in_for_slots);
                        }
                    }
                    for (outer_slot, _) in self.meter.each(in_for_slots) {
                        direct.insert(outer_slot);
                    }
                }
                ViewNode::Children { slot, fallback, .. } => {
                    if in_branch {
                        direct.insert(slot.as_ref().map(|n| n.text.clone()));
                    }
                    self.scan_children_cond(fallback, in_branch, direct, forwards);
                }
            }
        }
    }

    fn collect_children_slots_with_branch(
        &self,
        nodes: &[ViewNode],
        in_branch: bool,
        out: &mut Vec<(Option<String>, bool)>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(el) => self.collect_children_slots_with_branch(&el.children, in_branch, out),
                ViewNode::If { condition, then, otherwise, .. } => {
                    let next_branch = in_branch || !is_compile_time_has_slot(self.meter, condition);
                    self.collect_children_slots_with_branch(core::slice::from_ref(then.as_ref()), next_branch, out);
                    if let Some(side) = otherwise {
                        self.collect_children_slots_with_branch(core::slice::from_ref(side.as_ref()), next_branch, out);
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let next_branch = in_branch || !is_compile_time_has_slot(self.meter, arm);
                    for case in self.meter.each(cases) {
                        self.collect_children_slots_with_branch(core::slice::from_ref(&case.shows), next_branch, out);
                    }
                }
                ViewNode::Use(used) => {
                    self.collect_children_slots_with_branch(&used.children, in_branch, out);
                    for sf in self.meter.each(&used.named_slots) {
                        self.collect_children_slots_with_branch(&sf.nodes, in_branch, out);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.collect_children_slots_with_branch(&row.body, true, out);
                    } else {
                        self.collect_children_slots_with_branch(&row.row.children, true, out);
                        for sf in self.meter.each(&row.row.named_slots) {
                            self.collect_children_slots_with_branch(&sf.nodes, true, out);
                        }
                    }
                }
                ViewNode::Children { slot, fallback, .. } => {
                    out.push((slot.as_ref().map(|n| n.text.clone()), in_branch));
                    self.collect_children_slots_with_branch(fallback, in_branch, out);
                }
            }
        }
    }

    fn exit_placements_in(
        &self,
        file: usize,
        nodes: &[ViewNode],
        in_branch: bool,
        allow_root: bool,
        conditional_children: &[std::collections::BTreeSet<Option<String>>],
        bad: &mut Vec<(usize, Span, String)>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    if let Some(anim) = &element.exit_animation
                        && !in_branch
                        && !allow_root
                    {
                        bad.push((file, anim.span, element.tag.text.clone()));
                    }
                    self.exit_placements_in(file, &element.children, in_branch, false, conditional_children, bad);
                }
                ViewNode::If { condition, then, otherwise, .. } => {
                    let compile_only = is_compile_time_has_slot(self.meter, condition);
                    let (next_branch, next_root) = if compile_only { (in_branch, allow_root) } else { (true, false) };
                    self.exit_placements_in(file, core::slice::from_ref(then.as_ref()), next_branch, next_root, conditional_children, bad);
                    if let Some(otherwise) = otherwise {
                        self.exit_placements_in(file, core::slice::from_ref(otherwise.as_ref()), next_branch, next_root, conditional_children, bad);
                    }
                }
                ViewNode::Match { arm, cases, .. } => {
                    let compile_only = is_compile_time_has_slot(self.meter, arm);
                    let (next_branch, next_root) = if compile_only { (in_branch, allow_root) } else { (true, false) };
                    for case in self.meter.each(cases) {
                        self.exit_placements_in(file, core::slice::from_ref(&case.shows), next_branch, next_root, conditional_children, bad);
                    }
                }
                ViewNode::Use(used) => {
                    let allow_default = conditional_children.get(used.component.0).is_some_and(|set| set.contains(&None));
                    self.exit_placements_in(file, &used.children, in_branch, allow_default, conditional_children, bad);
                    for slot_fill in self.meter.each(&used.named_slots) {
                        let allow_named = conditional_children
                            .get(used.component.0)
                            .is_some_and(|set| set.contains(&Some(slot_fill.name.text.clone())));
                        self.exit_placements_in(file, &slot_fill.nodes, in_branch, allow_named, conditional_children, bad);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.exit_placements_in(file, &row.body, false, true, conditional_children, bad);
                    } else {
                        self.exit_placements_in(file, &row.row.children, true, false, conditional_children, bad);
                        for slot_fill in self.meter.each(&row.row.named_slots) {
                            self.exit_placements_in(file, &slot_fill.nodes, true, false, conditional_children, bad);
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    self.exit_placements_in(file, fallback, in_branch, false, conditional_children, bad);
                }
            }
        }
    }

    /// Enforces `view.children_twice` (each slot may appear at most once per
    /// rendered branch) and returns the set of slots (`None` = unnamed default,
    /// `Some(name)` = named slot) that provide non-empty fallback nodes.
    fn check_children_once_per_branch(&mut self, component: usize, view: &[ViewNode]) -> HashSet<Option<String>> {
        let file = self.site_file(Site::Component(component));
        let mut seen: std::collections::BTreeMap<Option<String>, Span> = std::collections::BTreeMap::new();
        let mut fallbacks: HashSet<Option<String>> = HashSet::new();
        self.check_children_branch_nodes(file, view, &mut seen, &mut fallbacks);
        fallbacks
    }

    fn check_children_branch_nodes(
        &mut self,
        file: usize,
        nodes: &[ViewNode],
        seen: &mut std::collections::BTreeMap<Option<String>, Span>,
        fallbacks: &mut HashSet<Option<String>>,
    ) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Children { span, slot, fallback } => {
                    let key = slot.as_ref().map(|n| n.text.clone());
                    if !fallback.is_empty() {
                        fallbacks.insert(key.clone());
                    }
                    if let Some(name) = &key {
                        if let Some(&first_at) = seen.get(&key) {
                            let label = format!("`{} {name}`", words::CHILDREN);
                            let message = format!("{label} appears more than once in the same rendered branch");
                            let also = vec![Seen { file, at: first_at, note: format!("the first {label} is here") }];
                            self.raise(Raised { also, ..Raised::new(file, *span, ids::VIEW_CHILDREN_TWICE, message, ids::VIEW_CHILDREN_TWICE.remedy()) });
                        } else {
                            seen.insert(key, *span);
                        }
                    }
                    if !fallback.is_empty() {
                        self.check_children_branch_nodes(file, fallback, seen, fallbacks);
                    }
                }
                ViewNode::Element(el) => {
                    self.check_children_branch_nodes(file, &el.children, seen, fallbacks);
                }
                ViewNode::Use(used) => {
                    self.check_children_branch_nodes(file, &used.children, seen, fallbacks);
                    for slot_fill in self.meter.each(&used.named_slots) {
                        self.check_children_branch_nodes(file, &slot_fill.nodes, seen, fallbacks);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.check_children_branch_nodes(file, &row.body, seen, fallbacks);
                    } else {
                        self.check_children_branch_nodes(file, &row.row.children, seen, fallbacks);
                        for slot_fill in self.meter.each(&row.row.named_slots) {
                            self.check_children_branch_nodes(file, &slot_fill.nodes, seen, fallbacks);
                        }
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    let base = seen.clone();
                    let mut then_seen = base.clone();
                    self.check_children_branch_nodes(file, core::slice::from_ref(then.as_ref()), &mut then_seen, fallbacks);
                    let mut else_seen = base;
                    if let Some(otherwise) = otherwise {
                        self.check_children_branch_nodes(file, core::slice::from_ref(otherwise.as_ref()), &mut else_seen, fallbacks);
                    }
                    for (k, v) in self.meter.each(then_seen.iter()) {
                        seen.entry(k.clone()).or_insert(*v);
                    }
                    for (k, v) in self.meter.each(else_seen.iter()) {
                        seen.entry(k.clone()).or_insert(*v);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    let base = seen.clone();
                    for case in self.meter.each(cases) {
                        let mut case_seen = base.clone();
                        self.check_children_branch_nodes(file, core::slice::from_ref(&case.shows), &mut case_seen, fallbacks);
                        for (k, v) in self.meter.each(case_seen.iter()) {
                            seen.entry(k.clone()).or_insert(*v);
                        }
                    }
                }
            }
        }
    }

    /// The nodes of a view, each a child of a `stack` when `stack` says so,
    /// where it may be pinned, and held as `held` says. A `for` that no
    /// element holds is refused (`for.outside_element`), and one a `stack`
    /// holds (`for.in_stack`): its rows follow one another, and a stack's
    /// children lie over one another. What it holds is checked still.
    fn view_nodes(&mut self, component: usize, nodes: &'a [syn::Node], stack: bool, held: Held, named: &mut Named<'a>) -> Vec<ViewNode> {
        let is_branch = matches!(held, Held::Side | Held::ElseIf | Held::Case);
        if is_branch {
            self.in_conditional_branch = self.in_conditional_branch.saturating_add(1);
        }
        let mut out = Vec::new();
        let prev_child_index = self.view_child_index;
        for (index, node) in self.meter.each(nodes.iter().enumerate()) {
            self.view_child_index = index;
            match node {
                syn::Node::Element(element) if held == Held::Paragraph => {
                    self.view_paragraph_element(component, node, element, stack, named, &mut out);
                }
                syn::Node::Element(element) if self.in_select > 0 && element.tag.text != words::OPTION => {
                    self.view_select_non_option(component, element, named);
                }
                syn::Node::Element(element) => {
                    let top_level = held == Held::Top && self.view_parents.is_empty();
                    let is_root = top_level && nodes.len() == 1;
                    self.element(component, element, stack, is_root, top_level && nodes.len() > 1, named, &mut out);
                }
                syn::Node::If { .. } | syn::Node::IfCase { .. } if held == Held::Paragraph => {
                    let file = self.site_file(Site::Component(component));
                    self.paragraph_holds(file, node);
                }
                syn::Node::If { span, keep: false, otherwise: Some(otherwise), .. }
                | syn::Node::IfCase { span, keep: false, otherwise: Some(otherwise), .. }
                    if otherwise.else_if().is_some() =>
                {
                    self.view_chain_into(component, *span, node, stack, named, &mut out);
                }
                syn::Node::If { span, keep: true, condition, then, otherwise: Some(otherwise), .. } if otherwise.else_if().is_some() => {
                    self.view_keep_else_if(component, *span, condition, then, otherwise, stack, named);
                }
                syn::Node::IfCase { span, keep: true, head, written, then, otherwise: Some(otherwise), .. } if otherwise.else_if().is_some() => {
                    self.view_keep_case_else_if(component, *span, head, written, then, otherwise, stack, named);
                }
                syn::Node::If { span, keep, condition, written, then, otherwise, comments: _ } => {
                    self.view_if_into(component, *span, *keep, condition, written, then, otherwise.as_ref(), stack, named, &mut out);
                }
                syn::Node::IfCase { span, keep, head, written, then, otherwise, comments: _ } => {
                    self.view_if_case_into(component, *span, *keep, head, written, then, otherwise.as_ref(), stack, named, &mut out);
                }
                syn::Node::For { .. } if held == Held::Paragraph => {
                    let file = self.site_file(Site::Component(component));
                    self.paragraph_holds(file, node);
                }
                syn::Node::For { span, item, list, .. }
                    if self.table.is_some() && super::router::is_stack(list) && !self.authors_own(&self.cx(Site::Component(component)), words::STACK) =>
                {
                    let file = self.site_file(Site::Component(component));
                    self.stack_outside_root(file, *span, &item.text);
                }
                syn::Node::Match { span, value, written, cases, broken, chooser, comments: _ } => {
                    self.view_match_into(component, node, *span, value, written, cases, *broken, chooser, stack, held, named, &mut out);
                }
                syn::Node::For { span, item, index, list, attributes, body, comments: _ } => {
                    self.view_for_into(component, *span, item, index.as_ref(), list, attributes, body, stack, held, named, &mut out);
                }
            }
        }
        self.view_child_index = prev_child_index;
        if is_branch {
            self.in_conditional_branch = self.in_conditional_branch.saturating_sub(1);
        }
        out
    }

    #[inline(never)]
    fn view_paragraph_element(&mut self, component: usize, node: &'a syn::Node, element: &'a syn::Element, stack: bool, named: &mut Named<'a>, out: &mut Vec<ViewNode>) {
        if element.tag.text == words::TEXT {
            self.run_of = self.paragraph.clone();
            self.element(component, element, stack, false, false, named, out);
        } else if words::TAGS.contains(&element.tag.text.as_str()) || self.library_tag_of(component, element).is_some() { // unmetered: a fixed list of words
            let file = self.site_file(Site::Component(component));
            self.paragraph_holds(file, node);
            self.refused_tag_id(element, named);
        } else {
            let mut probe = Vec::new();
            self.element(component, element, stack, false, false, named, &mut probe);
            if !probe.is_empty() {
                let file = self.site_file(Site::Component(component));
                self.paragraph_holds(file, node);
            }
        }
    }

    #[inline(never)]
    fn view_select_non_option(&mut self, component: usize, element: &'a syn::Element, named: &mut Named<'a>) {
        let file = self.site_file(Site::Component(component));
        let message = format!("`{}` cannot appear inside a `{}`: only `{}` elements (or `if`, `match` or `for` holding them) go inside a `{}`", element.tag.text, words::SELECT, words::OPTION, words::SELECT);
        self.refuse(file, element.tag.span, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
        self.refused_tag_id(element, named);
    }

    #[inline(never)]
    fn push_boxed_view_node(out: &mut Vec<ViewNode>, node: Box<ViewNode>) {
        out.push(*node);
    }

    #[inline(never)]
    fn view_chain_into(&mut self, component: usize, span: Span, node: &'a syn::Node, stack: bool, named: &mut Named<'a>, out: &mut Vec<ViewNode>) {
        if let Some(node) = self.view_chain(component, span, node, stack, named) {
            Self::push_boxed_view_node(out, node);
        }
    }

    #[inline(never)]
    fn view_keep_else_if(
        &mut self,
        component: usize,
        span: Span,
        condition: &'a syn::Expr,
        then: &'a [syn::Node],
        otherwise: &'a syn::Nodes,
        stack: bool,
        named: &mut Named<'a>,
    ) {
        let mut cx = self.cx(Site::Component(component));
        let _ = self.condition(&mut cx, condition, Condition::View);
        let _ = self.side(component, span, then, stack, named, Held::Side);
        let file = self.site_file(Site::Component(component));
        let message = format!(
            "`{0} {1}` does not take `{2} {1}`: write `{0} {1}` with at most a single `{2}` branch",
            words::KEEP, words::IF, words::ELSE
        );
        self.refuse(file, otherwise.span, ids::VIEW_IF_ONE_ELEMENT, message, ids::VIEW_IF_ONE_ELEMENT.remedy());
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn view_keep_case_else_if(
        &mut self,
        component: usize,
        span: Span,
        head: &'a syn::IfCaseHead,
        written: &'a str,
        then: &'a [syn::Node],
        otherwise: &'a syn::Nodes,
        stack: bool,
        named: &mut Named<'a>,
    ) {
        let mut sink = Vec::new();
        self.view_if_case_into(component, span, true, head, written, then, None, stack, named, &mut sink);
        let file = self.site_file(Site::Component(component));
        let message = format!(
            "`{0} {1}` does not take `{2} {1}`: write `{0} {1}` with at most a single `{2}` branch",
            words::KEEP, words::IF, words::ELSE
        );
        self.refuse(file, otherwise.span, ids::VIEW_IF_ONE_ELEMENT, message, ids::VIEW_IF_ONE_ELEMENT.remedy());
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn view_if_case_into(
        &mut self,
        component: usize,
        span: Span,
        keep: bool,
        head: &'a syn::IfCaseHead,
        written: &'a str,
        then: &'a [syn::Node],
        otherwise: Option<&'a syn::Nodes>,
        stack: bool,
        named: &mut Named<'a>,
        out: &mut Vec<ViewNode>,
    ) {
        let mut cx = self.cx(Site::Component(component));
        let checked_head = self.check_if_case_head(&mut cx, head);
        let file = cx.file();
        let keep_with_binders = keep && !checked_head.binders.is_empty();
        if keep_with_binders {
            let names: Vec<&str> = self.meter.each(&checked_head.binders).map(|(n, _, _)| n.text.as_str()).collect();
            self.meter.charge(names.len());
            let bound = names.join(", "); // unmetered: charged above
            let variant_name = self
                .tagged_enums
                .get(checked_head.of.0)
                .and_then(|info| info.variants.get(checked_head.variant))
                .map_or("case", |v| v.syntax.name.text.as_str());
            let underscores = self
                .tagged_enums
                .get(checked_head.of.0)
                .and_then(|info| info.variants.get(checked_head.variant))
                .map(|v| {
                    let u: Vec<&str> = self.meter.each(&v.fields).map(|_| "_").collect();
                    self.meter.charge(u.len());
                    u.join(", ") // unmetered: charged above
                })
                .unwrap_or_else(|| "_".to_string());
            let subject_text = super::expected::spelled(&head.value).unwrap_or_else(|| "value".to_string());
            let message = format!(
                "`{keep_kw} {if_kw} {case_kw}` keeps its hidden subtree mounted while inactive and cannot bind payload variables ({bound}): use `{if_kw} {case_kw}` to mount when matched, or `{keep_kw} {if_kw} {subject_text} {is_kw} {variant_name}` / `{keep_kw} {if_kw} {case_kw} {variant_name}({underscores}) = {subject_text}` without payload bindings",
                keep_kw = words::KEEP,
                if_kw = words::IF,
                case_kw = words::CASE,
                is_kw = words::IS,
            );
            self.refuse(file, head.pattern_at, ids::MATCH_CASE_FORM, message, ids::MATCH_CASE_FORM.remedy());
        }
        let mut pushed = 0usize;
        if !checked_head.binders.is_empty() {
            let group = self.alloc_matched_group();
            for (bname, field_idx, fty) in self.meter.each(&checked_head.binders) {
                self.meter.charge(written.len());
                let (subj, extract) = if checked_head.refused || keep_with_binders {
                    (None, None)
                } else {
                    (
                        Some(checked_head.subject.clone()),
                        Some(out::MatchedExtract {
                            enum_id: checked_head.of,
                            from: vec![(checked_head.variant, *field_idx)],
                            ty: fty.clone(),
                            subject_group: group,
                        }),
                    )
                };
                let id = self.alloc_matched(subj, extract);
                self.view_matched.push((
                    bname.text.as_str(),
                    super::scope::Matched {
                        subject: &head.value,
                        ty: fty.clone(),
                        id,
                        refused: checked_head.refused || keep_with_binders,
                        fact: None,
                    },
                ));
                pushed = pushed.saturating_add(1);
            }
        }
        let then_node = self.side(component, span, then, stack, named, Held::Side);
        for _ in self.meter.each(0..pushed) {
            self.view_matched.pop();
        }
        let else_node = match otherwise {
            Some(otherwise) => self.side(component, otherwise.span, &otherwise.nodes, stack, named, Held::Side).map(Some),
            None => Some(None),
        };
        if checked_head.refused || keep_with_binders {
            return;
        }
        if let (Some(then_node), Some(else_node)) = (then_node, else_node) {
            if keep
                && (matches!(then_node.as_ref(), ViewNode::Children { .. })
                    || else_node.as_deref().is_some_and(|arm| matches!(arm, ViewNode::Children { .. })))
            {
                let message = format!(
                    "`{0} {1}` cannot directly wrap `{2}`: wrap `{2}` in a container element or use `{1}`",
                    words::KEEP, words::IF, words::CHILDREN
                );
                self.refuse(file, span, ids::VIEW_IF_ONE_ELEMENT, message, ids::VIEW_IF_ONE_ELEMENT.remedy());
            } else {
                self.meter.charge(written.len());
                let condition = out::Expr {
                    span: head.pattern_at,
                    ty: Ty::Boolean,
                    kind: out::ExprKind::IsVariant {
                        value: Box::new(checked_head.subject),
                        of: checked_head.of,
                        variant: checked_head.variant,
                    },
                };
                out.push(ViewNode::If { span, keep, condition, written: written.to_string(), then: then_node, otherwise: else_node });
            }
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn view_if_into(
        &mut self,
        component: usize,
        span: Span,
        keep: bool,
        condition: &'a syn::Expr,
        written: &'a str,
        then: &'a [syn::Node],
        otherwise: Option<&'a syn::Nodes>,
        stack: bool,
        named: &mut Named<'a>,
        out: &mut Vec<ViewNode>,
    ) {
        let mut cx = self.cx(Site::Component(component));
        let condition = self.condition(&mut cx, condition, Condition::View);
        let then = self.side(component, span, then, stack, named, Held::Side);
        let otherwise = match otherwise {
            Some(otherwise) => self.side(component, otherwise.span, &otherwise.nodes, stack, named, Held::Side).map(Some),
            None => Some(None),
        };
        if let (Some(then), Some(otherwise)) = (then, otherwise) {
            if keep
                && (matches!(then.as_ref(), ViewNode::Children { .. })
                    || otherwise.as_deref().is_some_and(|arm| matches!(arm, ViewNode::Children { .. })))
            {
                let file = self.site_file(Site::Component(component));
                let message = format!(
                    "`{0} {1}` cannot directly wrap `{2}`: wrap `{2}` in a container element or use `{1}`",
                    words::KEEP, words::IF, words::CHILDREN
                );
                self.refuse(file, span, ids::VIEW_IF_ONE_ELEMENT, message, ids::VIEW_IF_ONE_ELEMENT.remedy());
            } else {
                // The condition's words, copied once.
                self.meter.charge(written.len());
                out.push(ViewNode::If { span, keep, condition, written: written.to_string(), then, otherwise });
            }
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn view_match_into(
        &mut self,
        component: usize,
        node: &'a syn::Node,
        span: Span,
        value: &'a syn::Expr,
        written: &'a str,
        cases: &'a [syn::NodeCase],
        broken: bool,
        chooser: &'a syn::Chooser,
        stack: bool,
        held: Held,
        named: &mut Named<'a>,
        out: &mut Vec<ViewNode>,
    ) {
        let before = self.refusals.len();
        let checked = self.view_match(component, span, value, written, cases, broken, chooser, stack, named);
        if held == Held::Paragraph {
            if self.refusals.len() == before {
                let file = self.site_file(Site::Component(component));
                self.paragraph_holds(file, node);
            }
        } else if let Some(checked) = checked {
            Self::push_boxed_view_node(out, checked);
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn view_for_into(
        &mut self,
        component: usize,
        span: Span,
        item: &'a syn::Name,
        index: Option<&'a syn::Name>,
        list: &'a syn::Expr,
        attributes: &'a [syn::Attribute],
        body: &'a [syn::Node],
        stack: bool,
        held: Held,
        named: &mut Named<'a>,
        out: &mut Vec<ViewNode>,
    ) {
        let outside = match held {
            Held::Element | Held::Paragraph => None,
            Held::Top => Some("the top of this view"),
            Held::Side | Held::ElseIf => Some("a side of an `if`"),
            Held::Case => Some("a case of a `match`"),
        };
        let file = self.site_file(Site::Component(component));
        if let Some(outside) = outside {
            let message = format!("this `{0}` is {outside}, and the rows of a `{0}` sit inside the element that holds it", words::FOR);
            self.refuse(file, for_word(span), ids::FOR_OUTSIDE_ELEMENT, message, ids::FOR_OUTSIDE_ELEMENT.remedy());
        } else if stack {
            let message = format!("this `{}` is in a `{}`, and its rows follow one another", words::FOR, words::STACK);
            self.refuse(file, for_word(span), ids::FOR_IN_STACK, message, ids::FOR_IN_STACK.remedy());
        }
        let row = self.for_node(component, ForLine { span, item, index, list, attributes, body }, stack, named);
        if let (None, Some(row)) = (outside, row) {
            out.push(ViewNode::For(row));
        }
    }

    /// A view's `if` with `else if` lines, written at `span` (`node`): one
    /// region, as a view's `match` is, whose arms are its sides in order,
    /// its `else` last when it has one. Each condition is a boolean that
    /// narrows nothing, as a view `if`'s is, and each side is one element
    /// or one use ([`Self::side`]). The region's subject is the position
    /// of the first side whose condition holds, or the count of
    /// conditions when none does: the `else`, or no arm when there is
    /// none. A chain of more sides than a region has arms is refused where
    /// it is written (`limit.plan`).
    #[inline(never)]
    fn view_chain(&mut self, component: usize, span: Span, node: &'a syn::Node, stack: bool, named: &mut Named<'a>) -> Option<Box<ViewNode>> {
        enum ChainSide<'a> {
            If { span: Span, condition: &'a syn::Expr, written: &'a str, then: &'a [syn::Node], held: Held },
            IfCase { span: Span, head: &'a syn::IfCaseHead, written: &'a str, then: &'a [syn::Node], held: Held },
        }
        let mut sides: Vec<ChainSide<'a>> = Vec::new();
        let mut otherwise: Option<&'a syn::Nodes> = None;
        let mut next = Some((node, Held::Side));
        while let Some((cur, held)) = next {
            self.meter.charge(1);
            next = None;
            let after = match cur {
                syn::Node::If { span, condition, written, then, otherwise: after, .. } => {
                    sides.push(ChainSide::If { span: *span, condition, written: written.as_str(), then: then.as_slice(), held });
                    after
                }
                syn::Node::IfCase { span, head, written, then, otherwise: after, .. } => {
                    sides.push(ChainSide::IfCase { span: *span, head, written: written.as_str(), then: then.as_slice(), held });
                    after
                }
                _ => break,
            };
            match after {
                Some(after) => match after.else_if() {
                    Some(inner) => next = Some((inner, Held::ElseIf)),
                    None => otherwise = Some(after),
                },
                None => {}
            }
        }
        let mut checked = Vec::new();
        for side in self.meter.each(sides) {
            match side {
                ChainSide::If { span: at, condition, written, then, held } => {
                    let mut cx = self.cx(Site::Component(component));
                    let condition = self.condition(&mut cx, condition, Condition::View);
                    let shows = self.side(component, at, then, stack, named, held);
                    checked.push((at, condition, written, shows));
                }
                ChainSide::IfCase { span: at, head, written, then, held } => {
                    let mut cx = self.cx(Site::Component(component));
                    let checked_head = self.check_if_case_head(&mut cx, head);
                    let mut pushed = 0usize;
                    if !checked_head.binders.is_empty() {
                        let group = self.alloc_matched_group();
                        for (bname, field_idx, fty) in self.meter.each(&checked_head.binders) {
                            self.meter.charge(written.len());
                            let (subj, extract) = if checked_head.refused {
                                (None, None)
                            } else {
                                (
                                    Some(checked_head.subject.clone()),
                                    Some(out::MatchedExtract {
                                        enum_id: checked_head.of,
                                        from: vec![(checked_head.variant, *field_idx)],
                                        ty: fty.clone(),
                                        subject_group: group,
                                    }),
                                )
                            };
                            let id = self.alloc_matched(subj, extract);
                            self.view_matched.push((
                                bname.text.as_str(),
                                super::scope::Matched {
                                    subject: &head.value,
                                    ty: fty.clone(),
                                    id,
                                    refused: checked_head.refused,
                                    fact: None,
                                },
                            ));
                            pushed = pushed.saturating_add(1);
                        }
                    }
                    let shows = self.side(component, at, then, stack, named, held);
                    for _ in self.meter.each(0..pushed) {
                        self.view_matched.pop();
                    }
                    let condition = if checked_head.refused {
                        super::poisoned(at)
                    } else {
                        out::Expr {
                            span: head.pattern_at,
                            ty: Ty::Boolean,
                            kind: out::ExprKind::IsVariant {
                                value: Box::new(checked_head.subject),
                                of: checked_head.of,
                                variant: checked_head.variant,
                            },
                        }
                    };
                    checked.push((at, condition, written, shows));
                }
            }
        }
        let side_count = checked.len();
        let else_shows = otherwise.map(|otherwise| (otherwise.span, self.side(component, otherwise.span, &otherwise.nodes, stack, named, Held::Side)));
        let arms = side_count.saturating_add(usize::from(otherwise.is_some()));
        if arms > MAX_ARMS as usize {
            let file = self.site_file(Site::Component(component));
            let message = format!("this `{}` has {arms} sides, and an `{0}` in a view shows one of at most {MAX_ARMS}", words::IF);
            self.refuse(file, along(span.start, count(words::IF)), ids::LIMIT_PLAN, message, ids::LIMIT_PLAN.remedy());
            return None;
        }
        let position = |at: Span, index: usize| out::Expr { span: at, ty: Ty::Number, kind: out::ExprKind::Number(f64::from(u32::try_from(index).unwrap_or(MAX_ARMS))) };
        // The subject, built from the last condition out: the count of
        // conditions when none holds.
        let mut subject = position(span, side_count);
        let mut cases = Vec::new();
        for (index, (at, condition, written, shows)) in self.meter.each(checked.into_iter().enumerate().rev()) {
            let shows = shows?;
            subject = out::Expr {
                span: condition.span,
                ty: Ty::Number,
                kind: out::ExprKind::If { condition: Box::new(condition), then: Box::new(position(at, index)), otherwise: Box::new(subject) },
            };
            // The condition's words, copied once.
            self.meter.charge(written.len());
            cases.push(out::ShownCase { span: at, written: written.to_string(), shows });
        }
        cases.reverse();
        if let Some((at, shows)) = else_shows {
            cases.push(out::ShownCase { span: at, written: String::new(), shows: shows? });
        }
        Some(Self::box_view_match(span, Chosen::Conditions { otherwise: otherwise.is_some() }, subject, cases))
    }

    /// A view's `match`, written at `span`: the value matched and each
    /// case's pattern decided as a value `match` decides them
    /// ([`Self::cases`]), whether they cover every value asked unless a
    /// case's line was refused (`broken`), and each case's element or use
    /// ([`Self::side`]). The cases narrow nothing, as a view `if` does not.
    /// A `match` on a value that is never `none` is refused once its cases
    /// are checked ([`Checker::by_value`]), its edit given only where each
    /// case shows one element; and one whose cases the reader read as
    /// values ([`syn::Chooser::held`]) is refused with the choice of a
    /// value shown in an element. A `match` of more cases than a region
    /// has arms is refused where it is written (`limit.plan`).
    #[inline(never)]
    fn push_view_tagged_enum_binders(
        &mut self,
        decided: &super::expr::Decided<'a>,
        enum_id: out::TaggedEnumId,
        index: usize,
        value: &'a syn::Expr,
        written: &str,
    ) -> usize {
        let mut pushed = 0usize;
        if let Some(arm_binds) = decided.arm_bindings.get(index)
            && !arm_binds.is_empty()
        {
            let group = self.alloc_matched_group();
            let alts = match decided.patterns.get(index) {
                Some(out::Pattern::TaggedVariant { alts, .. }) => alts.as_slice(),
                _ => &[],
            };
            for (b_idx, (bname, bty)) in self.meter.each(arm_binds.iter().enumerate()) {
                let from: Vec<(usize, usize)> = self
                    .meter
                    .each(alts)
                    .filter_map(|alt| alt.field_indices.get(b_idx).map(|&fidx| (alt.variant, fidx)))
                    .collect();
                self.meter.charge(written.len());
                let refused_subj = is_poison(&decided.subject.ty);
                let (subj, extract) = if refused_subj {
                    (None, None)
                } else {
                    (
                        Some(decided.subject.clone()),
                        Some(out::MatchedExtract {
                            enum_id,
                            from,
                            ty: bty.clone(),
                            subject_group: group,
                        }),
                    )
                };
                let id = self.alloc_matched(subj, extract);
                self.view_matched.push((
                    bname.text.as_str(),
                    super::scope::Matched {
                        subject: value,
                        ty: bty.clone(),
                        id,
                        refused: refused_subj,
                        fact: None,
                    },
                ));
                pushed = pushed.saturating_add(1);
            }
        }
        pushed
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn view_match(
        &mut self,
        component: usize,
        span: Span,
        value: &'a syn::Expr,
        written: &str,
        cases: &'a [syn::NodeCase],
        broken: bool,
        chooser: &'a syn::Chooser,
        stack: bool,
        named: &mut Named<'a>,
    ) -> Option<Box<ViewNode>> {
        let mut cx = self.cx(Site::Component(component));
        // unmetered: one for each case, which `cases` charges as it decides it
        let heads: Vec<CaseAt<'a>> = cases.iter().map(|case| CaseAt { at: case.at, pattern: &case.pattern, sets: None, asks: None }).collect();
        // A `match` read with no cases kept, broken, is one whose cases
        // give values.
        let place = if broken && cases.is_empty() && !chooser.cases.is_empty() { Place::Shown } else { Place::View };
        let decided = self.cases(&mut cx, value, &heads, chooser, place);
        let before = self.refusals.len();
        // What each case shows: in a `match` that takes an option apart, a
        // case may show nothing (`None`), and `case some(v)` gives `v` in
        // what it shows.
        let mut shown: Vec<Option<Option<Box<ViewNode>>>> = Vec::new();
        // The id each case's `case some(v)` declares its name by.
        let mut ids: Vec<Option<usize>> = Vec::new();
        for (index, case) in self.meter.each(cases.iter().enumerate()) {
            if (decided.option || decided.tagged_enum.is_some()) && case.nodes.is_empty() {
                shown.push(None);
                ids.push(None);
                continue;
            }
            if let Some(enum_id) = decided.tagged_enum {
                ids.push(None);
                let pushed = self.push_view_tagged_enum_binders(&decided, enum_id, index, value, written);
                shown.push(Some(self.side(component, case.span, &case.nodes, stack, named, Held::Case)));
                for _ in self.meter.each(0..pushed) {
                    self.view_matched.pop();
                }
                continue;
            }
            // The local `case some(v)` declares, in reach in every part of
            // what its case shows ([`Checker::cx`]).
            let local = self.matched_local(&decided, index, &case.pattern, value);
            ids.push(local.as_ref().map(|(_, matched)| matched.id));
            // What a read of the name has every property of, kept for each
            // body that reads it ([`out::matched_subject`]): a copy for
            // each case that names it, charged as large as it is written.
            if let Some((_, matched)) = &local
                && self.meter.charge(written.len())
                && let Some(kept) = self.matched.get_mut(matched.id)
            {
                *kept = Some(decided.subject.clone());
            }
            let declares = local.is_some();
            if let Some(local) = local {
                self.view_matched.push(local);
            }
            shown.push(Some(self.side(component, case.span, &case.nodes, stack, named, Held::Case)));
            if declares {
                self.view_matched.pop();
            }
        }
        if decided.by_value {
            let elements = self.meter.each(cases).all(|case| matches!(case.nodes.as_slice(), [syn::Node::Element(_)]));
            let fits = !broken && elements && self.refusals.len() == before;
            let file = cx.file();
            self.by_value(file, chooser, &decided, place, fits);
            return None;
        }
        if !broken {
            self.exhaustive(&cx, span, &decided);
        }
        if cases.len() > MAX_ARMS as usize {
            let file = self.site_file(Site::Component(component));
            let message = format!("this `{}` has {} cases, and a `{0}` in a view shows one of at most {MAX_ARMS}", words::MATCH, cases.len());
            self.refuse(file, along(span.start, count(words::MATCH)), ids::LIMIT_PLAN, message, ids::LIMIT_PLAN.remedy());
            return None;
        }
        if broken {
            return None;
        }
        // unmetered: one for each case, which `cases` charged as it decided it
        let shown: Vec<Option<Box<ViewNode>>> = shown.into_iter().map(|shows| shows.map_or(Some(None), |shows| shows.map(Some))).collect::<Option<_>>()?;
        // A `match` whose every case shows nothing shows nothing, and is no
        // region.
        // unmetered: one for each case, which `cases` charged as it decided it
        if shown.iter().all(Option::is_none) {
            return None;
        }
        // The value matched and each case's pattern as written, copied
        // once.
        self.meter.charge(written.len());
        // unmetered: one for each case, which `cases` charged as it decided it
        let mut rows: Vec<_> = cases.iter().zip(decided.patterns).zip(shown).zip(ids).collect();
        // The `none` case first, as a `match` with `none` and `else` has it.
        if decided.some_first {
            rows.reverse();
        }
        // A case that shows nothing is shown by no arm: its position is
        // past the last.
        // unmetered: one for each case, which `cases` charged as it decided it
        let count = rows.iter().filter(|((_, shows), _)| shows.is_some()).count();
        let mut arms = Vec::new();
        let mut out_cases = Vec::new();
        for (((case, pattern), shows), declares) in self.meter.each(rows) {
            let index = if shows.is_some() { out_cases.len() } else { count };
            let position = out::Expr { span: case.at, ty: Ty::Number, kind: out::ExprKind::Number(f64::from(u32::try_from(index).unwrap_or(MAX_ARMS))) };
            // The arm-index expression only computes `0..count` and never reads
            // payload binders, so clear `field_indices` to avoid dead extractions.
            let arm_pattern = match pattern {
                out::Pattern::TaggedVariant { of, alts } => out::Pattern::TaggedVariant {
                    of,
                    alts: self
                        .meter
                        .each(alts)
                        .map(|alt| out::TaggedVariantAlt { variant: alt.variant, field_indices: Vec::new() })
                        .collect(),
                },
                other => other,
            };
            arms.push(out::Case { span: case.span, pattern: arm_pattern, value: position, declares, bindings: Vec::new() });
            if let Some(shows) = shows {
                self.meter.charge(case.written.len());
                out_cases.push(out::ShownCase { span: case.span, written: case.written.clone(), shows });
            }
        }
        let arm = out::Expr { span: decided.subject.span, ty: Ty::Number, kind: out::ExprKind::Match { value: Box::new(decided.subject), cases: arms } };
        Some(Self::box_view_match(span, Chosen::Value(written.to_string()), arm, out_cases))
    }

    #[inline(never)]
    fn box_view_match(span: Span, chosen: Chosen, arm: out::Expr, cases: Vec<out::ShownCase>) -> Box<ViewNode> {
        Box::new(ViewNode::Match { span, chosen, arm, cases })
    }

    #[inline(never)]
    fn pop_side_node(checked: &mut Vec<ViewNode>) -> Option<Box<ViewNode>> {
        match checked.pop() {
            Some(node @ (ViewNode::Element(_) | ViewNode::Use(_) | ViewNode::Children { .. })) => Some(Box::new(node)),
            _ => None,
        }
    }

    /// One side of a view's `if`, or one case of a view's `match` (`held`
    /// says which), written at `span`: one element or one use, which a
    /// plan's region shows and hides as one object, a child of what holds
    /// the `if` or the `match`.
    #[inline(never)]
    fn side(&mut self, component: usize, span: Span, nodes: &'a [syn::Node], stack: bool, named: &mut Named<'a>, held: Held) -> Option<Box<ViewNode>> {
        self.in_side = self.in_side.saturating_add(1);
        let mut checked = self.view_nodes(component, nodes, stack, held, named);
        self.in_side = self.in_side.saturating_sub(1);
        // A `for` alone on a side is refused as standing outside an
        // element (`for.outside_element`), and only so.
        if !matches!(nodes, [syn::Node::Element(_) | syn::Node::For { .. }]) {
            let file = self.site_file(Site::Component(component));
            let message = if held == Held::Case {
                format!("each case of a `{}` in a view shows one element, and this case holds {} lines", words::MATCH, nodes.len())
            } else if held == Held::ElseIf {
                format!("each side of an `{}` in a view shows one element, and this `{} {0}` holds {} lines", words::IF, words::ELSE, nodes.len())
            } else {
                format!("each side of an `{}` in a view shows one element, and this side holds {} lines", words::IF, nodes.len())
            };
            self.refuse(file, span, ids::VIEW_IF_ONE_ELEMENT, message, ids::VIEW_IF_ONE_ELEMENT.remedy());
            return None;
        }
        Self::pop_side_node(&mut checked)
    }

    /// Refuses a line beneath a paragraph that is not a `text` run
    /// (`paragraph.holds`).
    #[inline(never)]
    fn paragraph_holds(&mut self, file: usize, node: &syn::Node) {
        let (at, word) = node_word(node);
        let message = format!(
            "this paragraph holds `{word}` beneath it, and a paragraph holds only runs: each line beneath it is a `{}` with its words",
            words::TEXT
        );
        self.refuse(file, at, ids::PARAGRAPH_HOLDS, message, ids::PARAGRAPH_HOLDS.remedy());
    }

    /// Refuses an attribute written on a run that a run does not take,
    /// preserving foreign, row, input-event, animation-event, unwritten-CSS
    /// and unknown-attribute refusals where those apply.
    #[inline(never)]
    fn refuse_run_attribute(&mut self, component: usize, file: usize, tag: &'static str, attribute: &'a syn::Attribute) {
        let name = attribute.name.text.as_str();
        if self.foreign(file, name, || crate::foreign::attribute(name, attribute.name.span)) {
            // Refused from the foreign table.
        } else if self.table.is_some() && super::router::ROW_WORDS.contains(&name) { // unmetered: three words
            let shown = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
            self.row_word_misplaced(file, &attribute.name, &attribute.value, shown);
        } else if words::INPUT_EVENTS.contains(&name) { // unmetered: a fixed list of words
            let message = format!("`{name}` goes on an `{}`, and this is a `{tag}`", words::INPUT);
            self.refuse(file, attribute.name.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
        } else if words::OTHER_EVENTS.contains(&name) { // unmetered: a fixed list of words
            let message = format!("`{name}` is not an event of an element: the end of the animation an element plays is `{}`", words::ANIMATIONEND);
            self.refuse(file, attribute.name.span, ids::ANIMATIONEND_SPELLING, message, ids::ANIMATIONEND_SPELLING.remedy());
        } else if words::VIDEO_EVENTS.contains(&name) { // unmetered: a fixed list of words
            let message = format!("`{name}` goes on a `{}`, and this is a `{tag}`", words::VIDEO);
            self.refuse(file, attribute.name.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
        } else if name == words::DISABLED {
            let _ = self.disabled(component, file, tag, 0, attribute);
        } else if name == words::CHECKED {
            let _ = self.checked(component, file, tag, 0, attribute);
        } else if words::takes(name).is_some()
            || matches!(name, words::LABEL | words::ROLE | words::ANIMATION | words::ANIMATIONEND | words::COLOR_SCHEME)
        {
            let message = format!(
                "`{name}` does not go on a run: a run takes `color`, `font-weight`, `font-style`, `font-family` and `{}`",
                words::PRESS
            );
            self.refuse(file, attribute.name.span, ids::RUN_PROPERTY, message, ids::RUN_PROPERTY.remedy());
        } else if matches!(name, "lines" | "line-clamp") {
            let message = format!(
                "`{tag}` takes no attribute `{name}`: cut a long line with `{}=\"nowrap\" {}=\"ellipsis\"` on the paragraph, the `{}` above the runs",
                words::WHITE_SPACE,
                words::TEXT_OVERFLOW,
                words::TEXT,
            );
            let fix = Remedy::written(
                Written::LineClampOnRun,
                format!(
                    "Remove `{name}=` from the run and cut a long line with `{}=\"nowrap\" {}=\"ellipsis\"` on the paragraph, the `{}` above the runs.",
                    words::WHITE_SPACE,
                    words::TEXT_OVERFLOW,
                    words::TEXT,
                ),
            );
            self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, fix);
        } else if !self.unwritten_property(file, &attribute.name) {
            self.unknown_attribute(file, tag, &attribute.name);
        }
    }

    /// Checks a run's placed class attributes against [`words::RUN_TAKES`]
    /// and merges its paragraph's inherited text looks where the run gives
    /// none of its own.
    #[inline(never)]
    fn apply_run_looks(
        &mut self,
        file: usize,
        element: &'a syn::Element,
        class_at: Option<Span>,
        run: Option<Vec<AttributeDecl>>,
        attributes: &mut Vec<AttributeDecl>,
    ) -> (Vec<String>, Vec<AttributeDecl>) {
        if let Some(bad) = self.meter.each(&*attributes).find(|attribute| !words::RUN_TAKES.contains(&attribute.name.text.as_str())) {
            let at = class_at.unwrap_or(element.tag.span);
            let message = format!(
                "`{}=` gives this run `{}`, and a run takes `color`, `font-weight`, `font-style`, `font-family` and `{}`",
                words::CLASS,
                bad.name.text,
                words::PRESS
            );
            self.refuse(file, at, ids::RUN_PROPERTY, message, ids::RUN_PROPERTY.remedy());
        }
        attributes.retain(|attribute| words::RUN_TAKES.contains(&attribute.name.text.as_str()));
        let mut run_inherited = Vec::new();
        let mut run_own_attributes = Vec::new();
        for own in self.meter.each(&*attributes) {
            if super::look::holds_unset(self.meter, &own.value) {
                run_own_attributes.push(own.clone());
            }
        }
        if let Some(inherited) = &run {
            for parent_attr in self.meter.each(inherited) {
                if let Some(own) = self.meter.each(attributes.iter_mut()).find(|attribute| attribute.name.text == parent_attr.name.text) {
                    let (filled, line, _) = self.filled((&own.value, own.lines.value), (&parent_attr.value, parent_attr.lines.value));
                    own.value = filled;
                    own.lines.value = line;
                } else {
                    self.meter.charge(parent_attr.name.text.len());
                    run_inherited.push(parent_attr.name.text.clone());
                    attributes.push(parent_attr.clone());
                }
            }
        }
        (run_inherited, run_own_attributes)
    }

    /// Moves a paragraph's inherited text looks (`font-size`, `line-height`,
    /// `letter-spacing`, `font-weight`, `font-style`, `font-family`,
    /// `text-decoration`, `text-transform`) out of its own attributes so each
    /// run receives them before choosing its face, and copies `white-space`
    /// onto each run while keeping it on the paragraph for `TextBase`.
    #[inline(never)]
    fn take_paragraph_looks(
        &mut self,
        file: usize,
        element: &'a syn::Element,
        disabled: Option<&Shown>,
        attributes: &mut Vec<AttributeDecl>,
    ) -> Vec<AttributeDecl> {
        let mut inherited = Vec::new();
        for name in words::PARAGRAPH_INHERITED { // unmetered: eight words
            let Some(mut attr) = self.taken(attributes, name) else { continue };
            if let Some(part) = attr.disabled.take() {
                match disabled {
                    Some(Shown::Fixed(out::Expr { kind: out::ExprKind::Boolean(true), .. })) => attr.value = part,
                    Some(Shown::Fixed(out::Expr { kind: out::ExprKind::Boolean(false), .. })) | None => {}
                    Some(Shown::Bound(cond) | Shown::Fixed(cond)) => attr.value = self.when(cond, part, attr.value),
                    _ => {}
                }
            }
            if name == words::FONT_FAMILY && self.written_family(&attr.value).is_none() {
                let message = format!("`{}` here is not a font's name written out", words::FONT_FAMILY);
                let at = self.written_on(element, words::FONT_FAMILY);
                self.refuse(file, at, ids::FONT_RUNS, message, ids::FONT_RUNS.remedy());
                continue;
            }
            inherited.push(attr);
        }
        if let Some(mut attr) = self.meter.each(&*attributes).find(|attribute| attribute.name.text == words::WHITE_SPACE).cloned() {
            if let Some(part) = attr.disabled.take() {
                match disabled {
                    Some(Shown::Fixed(out::Expr { kind: out::ExprKind::Boolean(true), .. })) => attr.value = part,
                    Some(Shown::Fixed(out::Expr { kind: out::ExprKind::Boolean(false), .. })) | None => {}
                    Some(Shown::Bound(cond) | Shown::Fixed(cond)) => attr.value = self.when(cond, part, attr.value),
                    _ => {}
                }
            }
            inherited.push(attr);
        }
        inherited
    }

    /// Gives an empty run implicit `""` content and refuses any lines
    /// written beneath a run (`run.holds`).
    #[inline(never)]
    fn finish_run(&mut self, file: usize, element: &'a syn::Element, refused_shown: bool, content: &mut Option<Content>) {
        if content.is_none() && !refused_shown {
            *content = Some(Content::Fixed(out::Expr {
                span: element.tag.span,
                ty: Ty::Text,
                kind: out::ExprKind::Text(String::new()),
            }));
        }
        if let Some(first) = element.children.first() {
            let (at, word) = node_word(first);
            let message = format!("this run holds `{word}` beneath it, and a run holds nothing: write its words after `{}`", words::TEXT);
            self.refuse(file, at, ids::RUN_HOLDS, message, ids::RUN_HOLDS.remedy());
        }
    }

    /// Refuses a `text` that has both its own words and lines beneath it
    /// (`text.words_and_runs`).
    #[inline(never)]
    fn refuse_words_and_runs(&mut self, file: usize, tag: &str, element: &'a syn::Element) -> bool {
        if let Some(first) = element.children.first() {
            let message = format!(
                "this `{tag}` has its own words and `{}` beneath it: a `{tag}` shows its own words or holds runs, not both",
                node_word(first).1
            );
            self.refuse(file, element.tag.span, ids::TEXT_WORDS_AND_RUNS, message, ids::TEXT_WORDS_AND_RUNS.remedy());
            true
        } else {
            false
        }
    }

    /// A tag of the language's, with its content, its attributes and what it
    /// holds, or a component used there ([`Self::use_of`]). A tag from
    /// another language is refused as the table of such forms says
    /// ([`crate::foreign::tag`]), and any other word (`view.unknown_tag`).
    /// A tag of the language's that a view is not drawn with is refused by
    /// name ([`Self::undrawn_tag`]), and the element is still checked.
    /// An attribute's name from another language is refused as that table
    /// says ([`crate::foreign::attribute`]), and what it is given is not
    /// read. A pin on an element whose parent is not a `stack` is refused
    /// (`pin.outside_stack`).
    fn element(&mut self, component: usize, element: &'a syn::Element, stack: bool, is_root: bool, multi_root: bool, named: &mut Named<'a>, out: &mut Vec<ViewNode>) {
        if let Some(info) = self.components.get(component) {
            self.meter.note_span(info.file, element.span);
        }
        let Some(CheckedElement { file, tag, is_run, paragraph, words_and_runs, mut refused_shown, inherited, mut decl }) =
            self.element_before_children(component, element, stack, is_root, multi_root, named, out)
        else {
            return;
        };
        let before = self.refusals.len();
        // An `svg`'s lines beneath it are its drawing's parts, read above;
        // a run holds nothing beneath it.
        let held: &'a [syn::Node] = if tag == words::SVG || is_run { &[] } else { &element.children };
        let child_held = if paragraph { Held::Paragraph } else { Held::Element };
        let holder = self.view_holder.replace(tag);
        let prev_holder_branch_depth = self.holder_branch_depth;
        self.holder_branch_depth = self.in_conditional_branch;
        let outer_paragraph = std::mem::replace(&mut self.paragraph, inherited);
        self.view_parents.push(out::HostTagParent {
            span: decl.span,
            tag: tag.to_string(),
            id: decl.id.as_ref().map(|id| id.text.clone()),
        });
        let host_tags_before = self.components.get(component).map_or(0, |info| info.host_tags.len());
        let placed_tags_before = self.placed_tags.len();
        self.view_steps.push(super::headings::Step::Line(out.len()));
        if tag == words::SELECT {
            self.in_select = self.in_select.saturating_add(1);
        }
        let outer_effects = std::mem::take(&mut self.child_shader_effects);
        let outer_paint = self.child_shader_paint.take();
        let mut children = self.view_nodes(component, held, tag == words::STACK, child_held, named);
        let child_effects = std::mem::replace(&mut self.child_shader_effects, outer_effects);
        let child_paint = std::mem::replace(&mut self.child_shader_paint, outer_paint);
        if tag == words::SELECT {
            self.in_select = self.in_select.saturating_sub(1);
        }
        self.view_steps.pop();
        self.view_parents.pop();
        self.paragraph = outer_paragraph;
        self.view_holder = holder;
        self.holder_branch_depth = prev_holder_branch_depth;
        let tags_added = self.components.get(component).map_or(0, |info| info.host_tags.len()) > host_tags_before
            || self.placed_tags.len() > placed_tags_before;
        if words_and_runs && (!children.is_empty() || tags_added) {
            refused_shown |= self.refuse_words_and_runs(file, tag, element);
            children.clear();
            if let Some(info) = self.components.get_mut(component) {
                info.host_tags.truncate(host_tags_before);
                info.host_tag_meta.truncate(host_tags_before);
            }
            self.placed_tags.truncate(placed_tags_before);
        }
        refused_shown |= self.refusals.len() > before;
        decl.children = children;
        decl.shader_effects = child_effects;
        if child_paint.is_some() {
            decl.shader_paint = child_paint;
        }
        self.element_after_children(file, tag, refused_shown, &decl);
        Self::push_element(out, decl);
    }

    #[inline(never)]
    fn push_element(out: &mut Vec<ViewNode>, decl: Box<ElementDecl>) {
        out.push(ViewNode::Element(*decl));
    }

    #[inline(never)]
    fn element_before_children(
        &mut self,
        component: usize,
        element: &'a syn::Element,
        stack: bool,
        is_root: bool,
        multi_root: bool,
        named: &mut Named<'a>,
        out: &mut Vec<ViewNode>,
    ) -> Option<CheckedElement> {
        let run = self.run_of.take();
        let is_run = run.is_some();
        let file = self.site_file(Site::Component(component));
        let written = element.tag.text.as_str();
        if written == words::SLOT {
            let message = format!(
                "`{}` fills a named slot directly beneath a component use, not here",
                words::SLOT
            );
            self.refuse(file, element.tag.span, ids::VIEW_SLOT_OUTSIDE_USE, message, ids::VIEW_SLOT_OUTSIDE_USE.remedy());
            return None;
        }
        if written == words::OVERRIDE {
            let message = format!(
                "`{}` overrides an element inside a component use, not here",
                words::OVERRIDE
            );
            self.refuse(file, element.tag.span, ids::OVERRIDE_OUTSIDE_USE, message, ids::OVERRIDE_OUTSIDE_USE.remedy());
            return None;
        }
        if written == words::CHILDREN {
            let slot_name: Option<syn::Name> = match &element.content {
                None => None,
                Some(expr) => match &expr.kind {
                    syn::ExprKind::Name(name) => Some(syn::Name { text: name.clone(), span: expr.span }),
                    _ => {
                        let message = format!(
                            "`{}` takes an optional slot name (as `{}` or `{} leading`), no attributes, and no call arguments",
                            words::CHILDREN,
                            words::CHILDREN,
                            words::CHILDREN
                        );
                        self.refuse(file, element.span, ids::VIEW_CHILDREN_FORM, message, ids::VIEW_CHILDREN_FORM.remedy());
                        return None;
                    }
                },
            };
            if element.arguments.is_some()
                || !element.attributes.is_empty()
                || !element.parts.is_empty()
            {
                let message = format!(
                    "`{}` takes no attributes or call arguments; wrap it in a `column` or `row` to style what is passed",
                    words::CHILDREN
                );
                self.refuse(file, element.span, ids::VIEW_CHILDREN_FORM, message, ids::VIEW_CHILDREN_FORM.remedy());
                return None;
            }
            let has_declared_slot = self.components.get(component).is_some_and(|info| match &slot_name {
                None => info.slot.is_some(),
                Some(name) => info.named_slots.contains_key(name.text.as_str()),
            });
            if !has_declared_slot {
                if !self.incomplete_component(component) {
                    let name = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
                    let message = match &slot_name {
                        None => format!(
                            "`{}` places the elements passed beneath a use of `{name}`, and `{name}` declares no `{}`",
                            words::CHILDREN,
                            words::SLOT
                        ),
                        Some(slot) => format!(
                            "`{} {}` places the named slot `{}` in `{name}`, and `{name}` declares no `{} {}`",
                            words::CHILDREN,
                            slot.text,
                            slot.text,
                            words::SLOT,
                            slot.text
                        ),
                    };
                    self.refuse(file, element.tag.span, ids::VIEW_CHILDREN_NO_SLOT, message, ids::VIEW_CHILDREN_NO_SLOT.remedy());
                }
                return None;
            }
            let fallback = if element.children.is_empty() {
                Vec::new()
            } else {
                if self.components.get(component).is_some_and(|info| info.syntax.transferable.is_some()) {
                    let name = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
                    let message = format!(
                        "`{name}` is `{}`, so `{}` can't hold fallback children",
                        words::TRANSFERABLE,
                        words::CHILDREN
                    );
                    self.refuse(file, element.tag.span, ids::TRANSFERABLE_SLOT, message, ids::TRANSFERABLE_SLOT.remedy());
                }
                self.view_nodes(component, &element.children, stack, Held::Element, named)
            };
            out.push(ViewNode::Children { span: element.span, slot: slot_name, fallback });
            return None;
        }
        // unmetered: a fixed list of words
        if words::SVG_PARTS.contains(&written) {
            let message = format!("`{written}` is a part of a drawing, and this one is outside any `{}`", words::SVG);
            self.refuse(file, element.tag.span, ids::SVG_OUTSIDE, message, ids::SVG_OUTSIDE.remedy());
            return None;
        }
        let mut host_module_tag: Option<String> = None;
        let mut library_widget_declared: Option<usize> = None;
        // unmetered: a fixed list of words
        let tag: &'static str = if let Some(known) = words::TAGS.iter().copied().find(|known| *known == written) {
            known
        } else if self.allow_host_modules && self.host_modules.contains(written) {
            host_module_tag = Some(written.to_owned());
            "box"
        } else if let Some(declared) = self.library_tag_of(component, element) {
            if self.is_canvas_tag(declared) {
                crate::library::CANVAS
            } else if self.is_shader_tag(declared) {
                crate::library::SHADER
            } else if self.is_model3d_tag(declared) {
                crate::library::MODEL3D
            } else if self.is_scene3d_tag(declared) {
                crate::library::SCENE3D
            } else if self.is_shader_effect_tag(declared) {
                self.check_shader_effect(component, file, element, named);
                return None;
            } else if self.is_shader_paint_tag(declared) {
                self.check_shader_paint(component, file, element, named);
                return None;
            } else if self.is_library_widget_tag(declared) {
                if !self.catalog.allows_library_widgets() {
                    let lib_path = self
                        .tags
                        .get(declared)
                        .and_then(|info| self.files.get(info.file))
                        .map_or("", |f| f.path);
                    let message = format!(
                        "`{written}` from `{lib_path}` is a library host widget, which is not admitted under catalog `{}`",
                        self.catalog.as_str()
                    );
                    self.refuse(
                        file,
                        element.tag.span,
                        ids::CATALOG_LIBRARY_DISALLOWED,
                        message,
                        ids::CATALOG_LIBRARY_DISALLOWED.remedy(),
                    );
                    return None;
                }
                let canonical_name = self
                    .tags
                    .get(declared)
                    .map(|info| info.syntax.name.text.clone())
                    .unwrap_or_else(|| written.to_owned());
                if !self.in_non_production
                    && let Some(info) = self.components.get_mut(component)
                {
                    info.library_widget_uses.push((declared, element.tag.span));
                }
                host_module_tag = Some(canonical_name);
                library_widget_declared = Some(declared);
                "box"
            } else {
                // A tag a library brings in: it goes with the element it
                // names, and is no node of the view ([`Self::view_tag`]).
                self.view_tag(component, declared, element, named);
                return None;
            }
        } else {
            let used = self.component_named(component, element, false, true, named)?;
            // A use draws no box of its own to hold a `::` part.
            for part in self.meter.each(&element.parts) {
                self.part_refused(file, part, written, false, true);
            }
            let cx = self.cx(Site::Component(component));
            if let Some(used) = self.use_of(cx, used, element, stack, named) {
                out.push(ViewNode::Use(used));
            }
            return None;
        };
        // An `input` with any part refused is no field a test can type
        // into: its steps are not checked against it.
        let refused_before = self.refusals.len();
        // What this element is given, by the key each writes: its content
        // is its `text`.
        let mut given: HashMap<&'a str, ()> = HashMap::new();
        // Whether what it shows was refused: its tag, its content, its
        // `text=`, or anything beneath it. A mistake there is refused
        // already, and what it would show is not known.
        let mut refused_shown = false;
        // An `image`'s content is the path of the file it shows, never
        // text ([`Self::picture`]).
        let image = tag == words::IMAGE;
        // A `video`'s content is the path of the file it plays, never
        // text ([`Self::video_file`]).
        let video = tag == words::VIDEO;
        // A `canvas`'s content is the path of the `.luau` drawing script it
        // runs, never text ([`Self::canvas_script`]).
        let canvas = tag == crate::library::CANVAS;
        // A `shader`'s content is the path of the `.wgsl` hook shader it runs.
        let shader = tag == crate::library::SHADER;
        // A `model3d`'s content is the path of the `.glb` 3D model it shows.
        let model3d = tag == crate::library::MODEL3D;
        // A `scene3d`'s content is the path of the `.luau` 3D scene script it runs.
        let scene3d = tag == crate::library::SCENE3D;
        let is_host_module = host_module_tag.is_some();
        if is_host_module && element.arguments.is_some() {
            let display_tag = element.tag.text.as_str();
            let message = format!(
                "`{display_tag}` host module takes attributes without parentheses: write `{display_tag} prop=value`"
            );
            self.refuse(file, element.tag.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, ids::VIEW_UNKNOWN_ATTRIBUTE.remedy());
        }
        // A `symbol`'s content is the name of the icon it draws, never
        // text ([`Self::symbol_drawing`]).
        let symbol = tag == words::SYMBOL;
        // An `input` shows its `value`: it takes no words after its tag,
        // and holds nothing ([`Self::input_holds`]).
        let input = tag == words::INPUT;
        let toggle = tag == words::TOGGLE;
        let slider = tag == words::SLIDER;
        let select = tag == words::SELECT;
        let option = tag == words::OPTION;
        let progress = tag == words::PROGRESS;
        let overlay = tag == words::OVERLAY;
        let takes_appearance = input || tag == words::BUTTON || toggle || slider || select;
        let focusable_control = takes_appearance;
        let non_focusable_builtin = !is_host_module
            && matches!(
                tag,
                "box"
                    | "column"
                    | "row"
                    | "stack"
                    | "text"
                    | "image"
                    | "svg"
                    | "video"
                    | "progress"
                    | "spacer"
                    | "scroll"
                    | "overlay"
            );
        if option && self.in_select == 0 {
            let message = format!("`{}` goes only inside a `{}`", words::OPTION, words::SELECT);
            self.refuse(file, element.tag.span, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
            refused_shown = true;
        }
        // An `svg`'s drawing is its parts beneath it, read with its own
        // attributes of the drawing ([`Self::svg_read`]).
        let svg = tag == words::SVG;
        let mut drawn_attributes = Vec::new();
        let mut picture: Option<(String, u32, u32)> = None;
        let mut picture_placeholder = false;
        let mut picture_choices: Option<(out::Expr, Vec<(String, u32, u32)>)> = None;
        let mut runtime_picture: Option<out::Expr> = None;
        let mut clip = None;
        let mut canvas_loaded = None;
        let mut canvas_inputs = Vec::new();
        let mut shader_loaded = None;
        let mut shader_inputs = Vec::new();
        let mut shader_geometry_explicit: Option<ShaderGeometry> = None;
        let mut shader_cols_override: Option<(u32, syn::Span)> = None;
        let mut shader_rows_override: Option<(u32, syn::Span)> = None;
        let mut shader_vertices_override: Option<(u32, syn::Span)> = None;
        let mut shader_instances_override: Option<(u32, syn::Span)> = None;
        let mut shader_paused: Option<Shown> = None;
        let mut shader_time_scale: Option<Shown> = None;
        let mut shader_feedback = false;
        let mut shader_depth: Option<Shown> = None;
        let mut shader_resolution_scale: Option<Shown> = None;
        let mut model3d_source: Option<Model3dSource> = None;
        let mut model3d_yaw: Option<Shown> = None;
        let mut model3d_pitch: Option<Shown> = None;
        let mut model3d_distance: Option<Shown> = None;
        let mut model3d_fov: Option<Shown> = None;
        let mut model3d_orbit: Option<Shown> = None;
        let mut model3d_auto_rotate: Option<Shown> = None;
        let mut model3d_environment: u32 = 0;
        let mut model3d_exposure: Option<Shown> = None;
        let mut model3d_tone_mapping: u32 = 0;
        let mut model3d_clip: Option<Shown> = None;
        let mut model3d_clip_time: Option<Shown> = None;
        let mut model3d_paused: Option<Shown> = None;
        let mut model3d_shadow: Option<Shown> = None;
        let mut scene3d_loaded: Option<Scene3dLoaded> = None;
        let mut scene3d_paused: Option<Shown> = None;
        let mut scene3d_time_scale: Option<Shown> = None;
        let mut scene3d_environment: Option<Scene3dEnvironment> = None;
        let mut scene3d_exposure: Option<Shown> = None;
        let mut scene3d_tone_mapping: u32 = 0;
        let mut scene3d_shadow: u32 = 0;
        let mut scene3d_resolution_scale: Option<Shown> = None;
        let mut scene3d_reduce_motion: u32 = 0;
        let mut scene3d_inputs: Vec<Scene3dInput> = Vec::new();
        let mut scene3d_attempted_inputs: HashSet<&'a str> = HashSet::new();
        let mut scene3d_extra_audio: Vec<String> = Vec::new();
        let mut scene3d_event_actions: HashMap<String, Press> = HashMap::new();
        let mut canvas_event_actions: HashMap<String, Press> = HashMap::new();
        let mut drawing = None;
        // `text=` or `src=` on an `image`, `video` or `canvas`, refused as the
        // one mistake of naming its file: it is not refused again as naming none.
        let mut text_on_image = false;
        let mut content = match &element.content {
            Some(written) if image => {
                given.insert(words::CONTENT_KEY, ());
                match self.image_picture(component, file, written) {
                    Some(CheckedPicture::Placeholder) => picture_placeholder = true,
                    Some(CheckedPicture::One(one)) => picture = Some(one),
                    Some(CheckedPicture::Choices(expr, choices)) => picture_choices = Some((expr, choices)),
                    Some(CheckedPicture::Runtime(expr)) => runtime_picture = Some(expr),
                    None => refused_shown = true,
                }
                None
            }
            Some(written) if video => {
                given.insert(words::CONTENT_KEY, ());
                clip = self.video_source(component, file, written);
                refused_shown |= clip.is_none();
                None
            }
            Some(written) if canvas => {
                given.insert(words::CONTENT_KEY, ());
                canvas_loaded = self.canvas_script(file, written);
                refused_shown |= canvas_loaded.is_none();
                None
            }
            Some(written) if shader => {
                given.insert(words::CONTENT_KEY, ());
                shader_loaded = self.shader_file(file, tag, written);
                refused_shown |= shader_loaded.is_none();
                None
            }
            Some(written) if model3d => {
                given.insert(words::CONTENT_KEY, ());
                model3d_source = self.model3d_source(file, component, written);
                refused_shown |= model3d_source.is_none();
                None
            }
            Some(written) if scene3d => {
                given.insert(words::CONTENT_KEY, ());
                scene3d_loaded = self.scene3d_script(file, written);
                refused_shown |= scene3d_loaded.is_none();
                None
            }
            Some(written) if symbol => {
                given.insert(words::CONTENT_KEY, ());
                drawing = self.symbol_drawing(file, written);
                refused_shown |= drawing.is_none();
                None
            }
            Some(written) if input => {
                given.insert(words::CONTENT_KEY, ());
                self.input_holds(file, written.span, "words after its tag");
                None
            }
            Some(written) if toggle || slider || select || progress => {
                given.insert(words::CONTENT_KEY, ());
                let message = format!("a `{tag}` takes no words after its tag");
                self.refuse(file, written.span, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
                refused_shown = true;
                None
            }
            Some(written) if svg => {
                given.insert(words::CONTENT_KEY, ());
                let message = format!("An `{tag}` takes no words after its tag: its drawing is the parts on the lines beneath it");
                self.refuse(file, written.span, ids::SVG_ATTRIBUTE, message, ids::SVG_ATTRIBUTE.remedy());
                refused_shown = true;
                None
            }
            Some(written) if is_host_module => {
                given.insert(words::CONTENT_KEY, ());
                let display_tag = element.tag.text.as_str();
                let message = format!("a `{display_tag}` host module takes no words after its tag");
                self.refuse(file, written.span, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
                refused_shown = true;
                None
            }
            Some(content) => {
                given.insert(words::CONTENT_KEY, ());
                let before = self.refusals.len();
                let content = self.content(component, file, tag, content);
                refused_shown |= self.refusals.len() > before;
                Some(content)
            }
            None => None,
        };
        let mut id = None;
        let mut shared_element = None;
        let mut press = None;
        let mut swiperight = None;
        let mut swipeleft = None;
        let mut swipeup = None;
        let mut swipedown = None;
        let mut swipe_mode = out::SwipeMode::Tug;
        let mut swipe_mode_span: Option<Span> = None;
        let mut swipe_threshold: Option<f32> = None;
        let mut swipe_threshold_span: Option<Span> = None;
        let mut drag_cross_axis: Option<f32> = None;
        let mut drag_cross_axis_span: Option<Span> = None;
        let mut scroll_axis = out::ScrollAxis::Y;
        let mut scroll_snap = out::ScrollSnap::None;
        let mut scroll_snap_span: Option<Span> = None;
        let mut scroll_snap_align = out::ScrollSnapAlign::Start;
        let mut scroll_snap_align_span: Option<Span> = None;
        let mut scroll_index_at: Option<&'a syn::Attribute> = None;
        let mut scroll_to_at: Option<&'a syn::Attribute> = None;
        let mut scroll_change_span: Option<Span> = None;
        let mut class = None;
        let mut class_at = None;
        let mut scheme = None;
        let mut status_bar: Option<Shown> = None;
        let mut home_bar: Option<Shown> = None;
        let mut fit = None;
        let mut poster: Option<VideoPoster> = None;
        let mut autoplay = false;
        let mut autoplay_span: Option<Span> = None;
        let mut paused: Option<Shown> = None;
        let mut paused_span: Option<Span> = None;
        let mut muted: Option<Shown> = None;
        let mut looping: Option<Shown> = None;
        let mut volume: Option<Shown> = None;
        let mut audio = VideoAudioPolicy::default();
        let mut playback_rate: Option<Shown> = None;
        let mut current_time: Option<Shown> = None;
        let mut video_ended: Option<Press> = None;
        let mut video_pause: Option<Press> = None;
        let mut video_playing: Option<Press> = None;
        let mut video_timeupdate: Option<Press> = None;
        let mut video_durationchange: Option<Press> = None;
        // Control attributes (`input`, `button`, `toggle`, `slider`, `select`, `option`).
        let (mut value_at, mut change, mut submit, mut placeholder, mut maxlength, mut kind) = (None, None, None, None, None, None);
        let (mut autofocus, mut autocomplete, mut return_key) = (false, None, None);
        let (mut appearance_val, mut min_at, mut max_at, mut step_at) = (None, None, None, None);
        // Read once what the element is to a screen reader is known.
        let (mut disabled_at, mut role_at, mut checked_at) = (None, None, None);
        // The animation it plays, read once its look is ([`Checker::animation`]),
        // its exit animation ([`Checker::exit_animation`]), what it runs when
        // that ends ([`Checker::animation_ended`]), and any scroll timeline it
        // declares or follows.
        let mut animation_at = None;
        let mut enter_animation_at = None;
        let mut exit_animation_at = None;
        let mut animationend = None;
        let mut animationcue = None;
        let mut transitionend_at = None;
        let mut scroll_timeline_at = None;
        let mut drag_timeline_at = None;
        let mut animation_timeline_at = None;
        let mut animation_range_at = None;
        let mut app_hatch: Option<String> = None;
        let mut app_popover: Option<(String, Span)> = None;
        let mut app_popover_target: Option<(String, Span)> = None;
        let mut app_command_for: Option<(String, Span, Span)> = None;
        let mut app_command: Option<(String, Span, Span)> = None;
        let mut app_data_attrs: Vec<out::AppDataAttr> = Vec::new();
        let mut app_events: Vec<out::AppEventDecl> = Vec::new();
        let mut anchor_decl: Option<out::AnchorDecl> = None;
        let mut overlay_anchor: Option<(String, Span)> = None;
        let mut overlay_anchor_refused = false;
        let mut overlay_placement = primer_plan::OverlayPlacement::Bottom;
        let mut overlay_offset: f32 = 8.0;
        let mut overlay_flip = true;
        let mut overlay_trap_focus = false;
        let mut overlay_dismiss: Option<Press> = None;
        let mut focus_ctrl: Option<Content> = None;
        let mut blur_ctrl: Option<Press> = None;
        let mut attributes = Vec::new();
        for attribute in self.meter.each(&element.attributes) {
            let name = attribute.name.text.as_str();
            if given.insert(name, ()).is_some() {
                let message = if name == words::CONTENT_KEY && element.content.is_some() {
                    format!("`{name}` gives this element's content again")
                } else {
                    format!("`{name}` is given twice on this element")
                };
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            if is_run && !words::RUN_TAKES.contains(&name) { // unmetered: a fixed list of words
                self.refuse_run_attribute(component, file, tag, attribute);
                continue;
            }
            if name == words::ID {
                id = self.element_id(file, &attribute.value, named);
            } else if name == words::SHARED_ELEMENT {
                shared_element = Some(self.label(component, &attribute.value));
            } else if svg && (name == words::VIEW_BOX || name == words::PRESERVE_ASPECT_RATIO || name == "x" || name == "y" || name == "transform" || (name != words::COLOR_PROPERTY && words::SVG_PAINT.contains(&name))) { // unmetered: a fixed list of words
                drawn_attributes.push(attribute);
            } else if name == words::PRESS && (input || toggle || slider || select || option || progress) {
                let message = if input {
                    format!("`{}` goes on any element but an `{}`: a tap on an `{}` starts typing", words::PRESS, words::INPUT, words::INPUT)
                } else if progress {
                    format!("`{}` does not go on a `{tag}`: a `{tag}` is a display indicator, not an interactive button", words::PRESS)
                } else {
                    format!("`{}` does not go on a `{tag}`: use `{}=` to respond to changes", words::PRESS, primer_plan::property::words::CHANGE)
                };
                self.refuse(file, attribute.name.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
            } else if name == words::PRESS {
                press = self.press(component, &attribute.value);
            } else if (name == words::SWIPERIGHT || name == words::SWIPELEFT || name == words::SWIPEUP || name == words::SWIPEDOWN) && (input || toggle || slider || select || option || progress || tag == "scroll") {
                let message = if input {
                    format!("`{name}` goes on any element but an `{}`: a swipe on an `{}` conflicts with text editing", words::INPUT, words::INPUT)
                } else if tag == "scroll" {
                    format!("`{name}` goes on any element but a `scroll`: a `scroll` owns its own drag")
                } else {
                    format!("`{name}` does not go on a `{tag}`: a `{tag}` owns its own interaction")
                };
                self.refuse(file, attribute.name.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
            } else if name == words::SWIPERIGHT {
                swiperight = self.press(component, &attribute.value);
            } else if name == words::SWIPELEFT {
                swipeleft = self.press(component, &attribute.value);
            } else if name == words::SWIPEUP {
                swipeup = self.press(component, &attribute.value);
            } else if name == words::SWIPEDOWN {
                swipedown = self.press(component, &attribute.value);
            } else if name == words::SWIPE_MODE {
                swipe_mode_span = Some(attribute.name.span);
                match &attribute.value.kind {
                    syn::ExprKind::Text(mode_text) => match mode_text.as_str() {
                        "tug" => swipe_mode = out::SwipeMode::Tug,
                        "throw" => swipe_mode = out::SwipeMode::Throw,
                        other => {
                            let message = format!("`{other}` is not a swipe mode: write `\"tug\"` or `\"throw\"`");
                            self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                        }
                    },
                    _ => {
                        let message = format!("`{}=` takes quoted text `\"tug\"` or `\"throw\"`", words::SWIPE_MODE);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if name == words::SWIPE_THRESHOLD {
                swipe_threshold_span = Some(attribute.name.span);
                match &attribute.value.kind {
                    syn::ExprKind::Number(n) if {
                        let v = *n as f32;
                        n.is_finite() && v.is_finite() && v > 0.0
                    } => {
                        swipe_threshold = Some(*n as f32);
                    }
                    _ => {
                        let message = format!("`{}=` takes a positive number of points, such as `{}=110`", words::SWIPE_THRESHOLD, words::SWIPE_THRESHOLD);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if name == words::DRAG_CROSS_AXIS {
                drag_cross_axis_span = Some(attribute.name.span);
                match &attribute.value.kind {
                    syn::ExprKind::Number(n) if n.is_finite() && (0.0..=1.0).contains(n) => {
                        drag_cross_axis = Some(*n as f32);
                    }
                    _ => {
                        let message = format!("`{}=` takes a number from `0` to `1`, such as `{}=0.35`", words::DRAG_CROSS_AXIS, words::DRAG_CROSS_AXIS);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if name == words::SCROLL_AXIS && tag == "scroll" {
                match &attribute.value.kind {
                    syn::ExprKind::Text(axis_text) => match axis_text.as_str() {
                        "y" => scroll_axis = out::ScrollAxis::Y,
                        "x" => scroll_axis = out::ScrollAxis::X,
                        "both" => scroll_axis = out::ScrollAxis::Both,
                        other => {
                            let message = format!("`{other}` is not a scroll axis: write `\"x\"`, `\"y\"`, or `\"both\"`");
                            self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                        }
                    },
                    _ => {
                        let message = format!("`{}=` on a `scroll` takes `\"x\"`, `\"y\"`, or `\"both\"`", words::SCROLL_AXIS);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if name == words::SCROLL_SNAP && tag == "scroll" {
                scroll_snap_span = Some(attribute.name.span);
                match &attribute.value.kind {
                    syn::ExprKind::Text(snap_text) => match snap_text.as_str() {
                        "none" => scroll_snap = out::ScrollSnap::None,
                        "page" => scroll_snap = out::ScrollSnap::Page,
                        "item" => scroll_snap = out::ScrollSnap::Item,
                        other => {
                            let message = format!("`{other}` is not a scroll snap mode: write `\"none\"`, `\"page\"`, or `\"item\"`");
                            self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                        }
                    },
                    _ => {
                        let message = format!("`{}=` on a `scroll` takes `\"none\"`, `\"page\"`, or `\"item\"`", words::SCROLL_SNAP);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if name == words::SCROLL_SNAP_ALIGN && tag == "scroll" {
                scroll_snap_align_span = Some(attribute.name.span);
                match &attribute.value.kind {
                    syn::ExprKind::Text(align_text) => match align_text.as_str() {
                        "start" => scroll_snap_align = out::ScrollSnapAlign::Start,
                        "center" => scroll_snap_align = out::ScrollSnapAlign::Center,
                        other => {
                            let message = format!("`{other}` is not a scroll snap alignment: write `\"start\"` or `\"center\"`");
                            self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                        }
                    },
                    _ => {
                        let message = format!("`{}=` on a `scroll` takes `\"start\"` or `\"center\"`", words::SCROLL_SNAP_ALIGN);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if name == words::SCROLL_INDEX && tag == "scroll" {
                scroll_index_at = Some(attribute);
            } else if name == words::SCROLL_TO && tag == "scroll" {
                scroll_to_at = Some(attribute);
            } else if name == primer_plan::property::words::CHANGE && (input || toggle || slider || select || tag == "scroll") {
                if tag == "scroll" {
                    scroll_change_span = Some(attribute.name.span);
                }
                let change_kind = if toggle {
                    ChangeKind::Bool
                } else if slider || tag == "scroll" {
                    ChangeKind::Number
                } else {
                    ChangeKind::Text
                };
                change = self.changed(component, &attribute.value, change_kind);
            } else if let Some(widget_idx) = library_widget_declared
                && let Some(widget_event_params) = {
                    let count = self.tags.get(widget_idx).map_or(0, |info| info.widget_events.len());
                    let mut found = None;
                    for ev_i in self.meter.each(0..count) {
                        if let Some(ev) = self.tags.get(widget_idx).and_then(|info| info.widget_events.get(ev_i))
                            && ev.name == name
                        {
                            found = Some(ev.params.clone());
                            break;
                        }
                    }
                    found
                }
            {
                if let Some(ev) = self.app_event_many(
                    component,
                    attribute.span,
                    name,
                    name,
                    &widget_event_params,
                    &attribute.value,
                ) {
                    app_events.push(ev);
                }
            } else if let Some(widget_idx) = library_widget_declared
                && let Some((tag_file, tag_name, prop_name, prop_ty)) = self.tags.get(widget_idx).and_then(|info| {
                    let &prop_idx = info.widget_props_by_name.get(name)?;
                    let field = info.widget_props.get(prop_idx)?;
                    let syn_name = info
                        .syntax
                        .fields
                        .get(prop_idx)
                        .filter(|f| f.name.text == name)
                        .or_else(|| info.syntax.fields.iter().find(|f| f.name.text == name)) // unmetered: bounded widget prop list
                        .map_or(&attribute.name, |f| &f.name);
                    Some((info.file, info.syntax.name.text.as_str(), syn_name, field.ty.clone()))
                })
            {
                if let Some(attr) = self.library_widget_prop_attr(
                    component,
                    tag_file,
                    tag_name,
                    prop_name,
                    attribute,
                    &prop_ty,
                ) {
                    app_data_attrs.push(attr);
                }
            } else if self.allow_host_modules
                && is_host_module
                && library_widget_declared.is_none()
                && let Some(&ev_name) = words::app::HOST_MODULE_EVENTS.iter().find(|known| **known == name) // unmetered: five words
            {
                if let Some(ev) = self.app_event(component, attribute.span, ev_name, ev_name, Some(Ty::Text), &attribute.value) {
                    app_events.push(ev);
                }
            } else if name == words::app::EVENT_HOVER {
                if let Some(ev) = self.app_event(component, attribute.span, words::app::EVENT_HOVER, words::app::PLAN_EVENT_HOVER, Some(Ty::Boolean), &attribute.value) {
                    app_events.push(ev);
                }
            } else if name == words::app::EVENT_CONTEXTMENU {
                if let Some(ev) = self.app_event(component, attribute.span, words::app::EVENT_CONTEXTMENU, words::app::PLAN_EVENT_CONTEXTMENU, None, &attribute.value) {
                    app_events.push(ev);
                }
            } else if name == words::app::EVENT_DBLCLICK {
                if let Some(ev) = self.app_event(component, attribute.span, words::app::EVENT_DBLCLICK, words::app::PLAN_EVENT_DBLCLICK, None, &attribute.value) {
                    app_events.push(ev);
                }
            } else if name == words::app::EVENT_KEY {
                if let Some(ev) = self.app_event(component, attribute.span, words::app::EVENT_KEY, words::app::PLAN_EVENT_KEYDOWN, Some(Ty::Text), &attribute.value) {
                    app_events.push(ev);
                }
            } else if name == words::app::EVENT_KEYUP {
                if let Some(ev) = self.app_event(component, attribute.span, words::app::EVENT_KEYUP, words::app::PLAN_EVENT_KEYUP, Some(Ty::Text), &attribute.value) {
                    app_events.push(ev);
                }
            } else if !is_host_module && name == words::app::POPOVER {
                if let Some(mode) = self.app_keyword_attr(file, name, words::app::POPOVER_MODES, &attribute.value) {
                    app_popover = Some((mode, attribute.span));
                }
            } else if !is_host_module && name == words::app::POPOVER_TARGET {
                if let Some(target_id) = self.app_nonempty_string_attr(file, name, &attribute.value) {
                    app_popover_target = Some((target_id, attribute.span));
                }
            } else if !is_host_module && name == words::app::COMMAND_FOR {
                if let Some(target_id) = self.app_nonempty_string_attr(file, name, &attribute.value) {
                    app_command_for = Some((target_id, attribute.name.span, attribute.span));
                }
            } else if !is_host_module && name == words::app::COMMAND {
                if let Some(cmd) = self.app_keyword_attr(file, name, words::app::COMMAND_NAMES, &attribute.value) {
                    app_command = Some((cmd, attribute.name.span, attribute.span));
                }
            } else if name == words::app::HATCH {
                if self.allow_hatches {
                    app_hatch = self.app_hatch_attr(file, &attribute.value);
                } else {
                    self.unknown_attribute(file, tag, &attribute.name);
                }
            } else if name.starts_with("data-") {
                if self.allow_hatches && words::app::is_valid_data_attr_name(name) {
                    if let Some(attr) = self.app_data_attr(component, file, attribute) {
                        app_data_attrs.push(attr);
                    }
                } else {
                    self.unknown_attribute(file, tag, &attribute.name);
                }
            } else if name == primer_plan::property::words::SUBMIT && input {
                submit = self.press(component, &attribute.value);
            } else if words::INPUT_EVENTS.contains(&name) { // unmetered: a fixed list of words
                let message = if name == primer_plan::property::words::CHANGE {
                    format!("`{name}` goes on an `{}`, `{}`, `{}` or `{}`, and this is a `{tag}`", words::INPUT, words::TOGGLE, words::SLIDER, words::SELECT)
                } else {
                    format!("`{name}` goes on an `{}`, and this is a `{tag}`", words::INPUT)
                };
                self.refuse(file, attribute.name.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
            } else if name == primer_plan::property::words::VALUE && (input || slider || select || option || progress) {
                value_at = Some(attribute);
            } else if name == words::PLACEHOLDER && (input || select) {
                let expr = self.shown_words(component, &attribute.value, Plain::Refused);
                placeholder = Some(if self.not_written_out(&expr).is_some() { Content::Bound(expr) } else { Content::Fixed(expr) });
            } else if name == words::MAXLENGTH && input {
                maxlength = self.maxlength(file, &attribute.value);
            } else if name == words::TYPE && input {
                kind = self.input_kind(component, file, &attribute.value);
            } else if name == words::AUTOFOCUS && input {
                if let Some(flag) = self.input_autofocus(file, &attribute.value) {
                    autofocus = flag;
                }
            } else if name == words::AUTOCOMPLETE && input {
                autocomplete = self.input_autocomplete(component, file, &attribute.value);
            } else if name == words::RETURN_KEY && input {
                return_key = self.input_return_key(component, file, &attribute.value);
            } else if name == words::APPEARANCE && takes_appearance {
                appearance_val = self.appearance(file, &attribute.value);
            } else if name == words::APPEARANCE {
                let message = format!("`{tag}` takes no attribute `{}`", words::APPEARANCE);
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::AppearanceNotControl, ids::APPEARANCE_NOT_CONTROL_FIX));
            } else if name == words::MIN && slider {
                min_at = Some(attribute);
            } else if name == words::MAX && (slider || progress) {
                max_at = Some(attribute);
            } else if name == words::STEP && slider {
                step_at = Some(attribute);
            } else if name == words::CLASS {
                class = self.choice(component, file, &attribute.value);
                class_at = Some(attribute.span);
            } else if name == words::DISABLED {
                disabled_at = Some(attribute);
            } else if name == words::ROLE {
                role_at = Some(attribute);
            } else if name == words::CHECKED {
                checked_at = Some(attribute);
            } else if name == words::ANIMATION {
                animation_at = Some(attribute);
            } else if name == words::ENTER_ANIMATION {
                enter_animation_at = Some(attribute);
            } else if name == words::EXIT_ANIMATION {
                exit_animation_at = Some(attribute);
            } else if name == words::ANIMATIONEND {
                animationend = Some((attribute.name.span, self.press(component, &attribute.value)));
            } else if name == words::ANIMATIONCUE {
                animationcue = Some((attribute.name.span, self.press(component, &attribute.value)));
            } else if name == words::TRANSITIONEND {
                transitionend_at = Some((attribute.name.span, self.press(component, &attribute.value)));
            } else if name == words::SCROLL_TIMELINE {
                scroll_timeline_at = Some(attribute);
            } else if name == words::DRAG_TIMELINE {
                drag_timeline_at = Some(attribute);
            } else if name == words::ANIMATION_TIMELINE {
                animation_timeline_at = Some(attribute);
            } else if name == words::ANIMATION_RANGE {
                animation_range_at = Some(attribute);
            } else if name == words::COLOR_SCHEME {
                scheme = self.color_scheme(component, file, attribute).map(|scheme| (scheme, attribute.name.span));
            } else if name == words::STATUS_BAR || name == words::HOME_BAR {
                if !is_root {
                    let message = if multi_root {
                        format!("`{name}` requires a single root element in the component's view")
                    } else {
                        format!("`{name}` may only be set on a component's root element")
                    };
                    self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, ids::VIEW_UNKNOWN_ATTRIBUTE.remedy());
                } else {
                    let worded = if name == words::STATUS_BAR { words::STATUS_BAR_WORDS } else { words::HOME_BAR_WORDS };
                    let checked = self.system_bar_attr(component, file, worded, attribute);
                    if name == words::STATUS_BAR {
                        status_bar = checked;
                    } else {
                        home_bar = checked;
                    }
                }
            } else if name == words::FIT && (image || video) {
                fit = self.image_fit(component, file, attribute);
            } else if name == words::FIT && symbol {
                // An icon is drawn whole in its box, never cropped or
                // stretched: its size is all there is to choose.
                let message = format!("`{tag}` takes no attribute `{name}`");
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::SymbolFit, ids::SYMBOL_FIT));
            } else if name == words::POSTER && video {
                poster = self.video_poster(component, file, &attribute.value);
            } else if name == words::AUTOPLAY && video {
                autoplay_span = Some(attribute.name.span);
                if let Some(value) = self.video_flag(file, name, &attribute.value) {
                    autoplay = value;
                }
            } else if name == words::PAUSED && video {
                paused_span = Some(attribute.name.span);
                paused = self.video_bool(component, file, name, &attribute.value);
            } else if name == words::MUTED && video {
                muted = self.video_bool(component, file, name, &attribute.value);
            } else if name == words::LOOP && video {
                looping = self.video_bool(component, file, name, &attribute.value);
            } else if name == words::VOLUME && video {
                volume = self.video_number(component, file, name, &attribute.value, Some(0.0), Some(1.0));
            } else if name == words::AUDIO && video {
                if let Some(policy) = self.video_audio(file, &attribute.value) {
                    audio = policy;
                }
            } else if name == words::PLAYBACK_RATE && video {
                playback_rate = self.video_number(
                    component,
                    file,
                    name,
                    &attribute.value,
                    Some(primer_plan::property::look::PLAYBACK_RATE_MIN),
                    Some(primer_plan::property::look::PLAYBACK_RATE_MAX),
                );
            } else if name == words::CURRENT_TIME && video {
                current_time = self.video_number(component, file, name, &attribute.value, Some(0.0), None);
            } else if name == words::VIDEO_ENDED && video {
                video_ended = self.press(component, &attribute.value);
            } else if name == words::VIDEO_PAUSE && video {
                video_pause = self.press(component, &attribute.value);
            } else if name == words::VIDEO_PLAYING && video {
                video_playing = self.press(component, &attribute.value);
            } else if name == words::VIDEO_TIMEUPDATE && video {
                video_timeupdate = self.video_seconds_event(component, words::VIDEO_TIMEUPDATE, &attribute.value);
            } else if name == words::VIDEO_DURATIONCHANGE && video {
                video_durationchange = self.video_seconds_event(component, words::VIDEO_DURATIONCHANGE, &attribute.value);
            } else if video && words::VIDEO_REFUSED_LOOP_BOUNDS.contains(&name) { // unmetered: two words
                let message = format!("`{tag}` takes no attribute `{name}`: loop bounds are not in Nux; trim the clip or loop the whole video with `{}=true`", words::LOOP);
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::VideoLoopBounds, ids::VIDEO_LOOP_BOUNDS_FIX));
            } else if video && words::VIDEO_REFUSED_LOADING.contains(&name) { // unmetered: two words
                let message = format!("`{tag}` takes no attribute `{name}`: components reveal immediately; show a still frame with `{}=` while loading", words::POSTER);
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::VideoLoading, ids::VIDEO_LOADING_FIX));
            } else if video && name == words::VIDEO_REFUSED_REENTRY {
                let message = format!("`{tag}` takes no attribute `{name}`: re-entry follows normal Nux stack and component lifetime");
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::VideoReentry, ids::VIDEO_REENTRY_FIX));
            } else if video && name == words::VIDEO_REFUSED_CAPTIONS {
                let message = format!("`{tag}` takes no attribute `{name}`: compose timed overlays in a `stack` using `{}=` and `{}`", words::VIDEO_TIMEUPDATE, words::TEXT);
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::VideoCaptions, ids::VIDEO_CAPTIONS_FIX));
            } else if video && name == words::VIDEO_REFUSED_CROP {
                let message = format!("`{tag}` takes no attribute `{name}`: use `{}=\"cover\"`, `\"contain\"` or `\"fill\"` with box clipping", words::FIT);
                self.refuse(file, attribute.name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, Remedy::here(Written::VideoCrop, ids::VIDEO_CROP_FIX));
            } else if scene3d && name == words::PAUSED {
                scene3d_paused = self.scene3d_bool_attr(component, file, name, &attribute.value);
            } else if scene3d && name == words::SHADER_TIME_SCALE {
                scene3d_time_scale = self.scene3d_number_in_range(component, file, name, &attribute.value, Some(0.0), Some(4.0));
            } else if scene3d && name == words::MODEL3D_ENVIRONMENT {
                if let Some(env) = self.scene3d_environment_attr(component, file, &attribute.value) {
                    scene3d_environment = Some(env);
                }
            } else if scene3d && name == words::MODEL3D_EXPOSURE {
                scene3d_exposure = self.scene3d_number_in_range(component, file, name, &attribute.value, None, None);
            } else if scene3d && name == words::MODEL3D_TONE_MAPPING {
                if let Some(tm) = self.parse_scene3d_tone_mapping(file, &attribute.value) {
                    scene3d_tone_mapping = tm;
                }
            } else if scene3d && name == words::MODEL3D_SHADOW {
                if let Some(shadow_mode) = self.parse_scene3d_shadow(file, &attribute.value) {
                    scene3d_shadow = shadow_mode;
                }
            } else if scene3d && name == words::SHADER_RESOLUTION_SCALE {
                scene3d_resolution_scale = self.scene3d_number_in_range(component, file, name, &attribute.value, Some(0.25), Some(2.0));
            } else if scene3d && name == words::SCENE3D_REDUCE_MOTION {
                if let Some(policy) = self.parse_scene3d_reduce_motion(file, &attribute.value) {
                    scene3d_reduce_motion = policy;
                }
            } else if scene3d && name == "script" {
                let message = format!("a `{tag}` names its script in quotes after the tag, not with `script=`");
                self.refuse(file, attribute.name.span, ids::SCENE3D_SOURCE, message, ids::SCENE3D_SOURCE.remedy());
                text_on_image = true;
                refused_shown = true;
            } else if scene3d
                && let Some(decl) = scene3d_loaded
                    .as_ref()
                    .and_then(|loaded| loaded.cached.analysis.input_by_name(name))
                    .cloned()
            {
                scene3d_attempted_inputs.insert(name);
                if let Some(value) = self.scene3d_input_value(component, file, &decl, &attribute.value, &mut scene3d_extra_audio) {
                    scene3d_inputs.push(Scene3dInput {
                        span: attribute.span,
                        name: attribute.name.clone(),
                        kind: decl.kind,
                        value,
                    });
                }
            } else if scene3d
                && let Some(decl) = scene3d_loaded
                    .as_ref()
                    .and_then(|loaded| loaded.cached.analysis.event_by_name(name))
                    .cloned()
            {
                if let Some(action) = self.scene3d_event_action(component, &decl, &attribute.value) {
                    scene3d_event_actions.insert(decl.name, action);
                }
            } else if canvas
                && let Some(decl) = canvas_loaded
                    .as_ref()
                    .and_then(|loaded| loaded.analysis.event_by_name(name))
                    .cloned()
            {
                if let Some(action) = self.scene3d_event_action(component, &decl, &attribute.value) {
                    canvas_event_actions.insert(decl.name, action);
                }
            } else if words::OTHER_EVENTS.contains(&name) { // unmetered: a fixed list of words
                let message = format!("`{name}` is not an event of an element: the end of the animation an element plays is `{}`", words::ANIMATIONEND);
                self.refuse(file, attribute.name.span, ids::ANIMATIONEND_SPELLING, message, ids::ANIMATIONEND_SPELLING.remedy());
            } else if words::VIDEO_EVENTS.contains(&name) && !video { // unmetered: a fixed list of words
                let message = format!("`{name}` goes on a `{}`, and this is a `{tag}`", words::VIDEO);
                self.refuse(file, attribute.name.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
            } else if canvas && let Some(decl) = canvas_loaded.as_ref().and_then(|loaded| loaded.analysis.input_by_name(name)).cloned() {
                if let Some(value) = self.canvas_input_value(component, file, &decl, &attribute.value) {
                    canvas_inputs.push(CanvasInput {
                        span: attribute.span,
                        name: attribute.name.clone(),
                        kind: decl.kind,
                        value,
                    });
                }
            } else if canvas && name == "script" {
                let message = format!("a `{tag}` names its script in quotes after the tag, not with `script=`");
                self.refuse(file, attribute.name.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
                text_on_image = true;
                refused_shown = true;
            } else if shader && name == words::SHADER_GEOMETRY {
                if let Some(geom) = self.parse_shader_geometry(file, &attribute.value, true) {
                    shader_geometry_explicit = Some(geom);
                }
            } else if shader && name == words::SHADER_COLUMNS {
                if let Some(cols) = self.fixed_u32_in_range(file, name, &attribute.value, 1, 128) {
                    shader_cols_override = Some((cols, attribute.span));
                }
            } else if shader && name == words::SHADER_ROWS {
                if let Some(rows) = self.fixed_u32_in_range(file, name, &attribute.value, 1, 128) {
                    shader_rows_override = Some((rows, attribute.span));
                }
            } else if shader && name == words::SHADER_INSTANCES {
                if let Some(instances) = self.fixed_u32_in_range(file, name, &attribute.value, 1, 65_536) {
                    shader_instances_override = Some((instances, attribute.span));
                }
            } else if shader && name == words::SHADER_VERTICES {
                if let Some(vertices) = self.fixed_u32_in_range(file, name, &attribute.value, 1, 65_536) {
                    shader_vertices_override = Some((vertices, attribute.span));
                }
            } else if shader && name == words::PAUSED {
                shader_paused = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if shader && name == words::SHADER_TIME_SCALE {
                shader_time_scale = self.checked_number_attr(component, file, name, &attribute.value);
            } else if shader && name == words::SHADER_FEEDBACK {
                if let Some(flag) = self.fixed_bool_attr(file, name, &attribute.value) {
                    shader_feedback = flag;
                }
            } else if shader
                && (name == words::SHADER_DEPTH_BUFFER
                    || (name == words::SHADER_DEPTH
                        && shader_loaded
                            .as_ref()
                            .and_then(|loaded| self.lookup_shader_input(loaded, name))
                            .is_none()))
            {
                shader_depth = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if shader && name == words::SHADER_RESOLUTION_SCALE {
                shader_resolution_scale = self.checked_number_attr(component, file, name, &attribute.value);
            } else if shader && let Some(matched) = shader_loaded.as_ref().and_then(|loaded| self.lookup_shader_input(loaded, name)) {
                if let Some(input) = self.check_shader_input(component, file, tag, &attribute.name, attribute.span, &matched, &attribute.value) {
                    shader_inputs.push(input);
                }
            } else if model3d && name == words::MODEL3D_YAW {
                model3d_yaw = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_PITCH {
                model3d_pitch = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_DISTANCE {
                model3d_distance = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_FOV {
                model3d_fov = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_ORBIT {
                model3d_orbit = self.checked_orbit_attr(component, file, &attribute.value);
            } else if model3d && name == words::MODEL3D_AUTO_ROTATE {
                model3d_auto_rotate = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_ENVIRONMENT {
                if let Some(preset) = self.parse_model3d_environment(file, &attribute.value) {
                    model3d_environment = preset;
                }
            } else if model3d && name == words::MODEL3D_EXPOSURE {
                model3d_exposure = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_TONE_MAPPING {
                if let Some(tm) = self.parse_model3d_tone_mapping(file, &attribute.value) {
                    model3d_tone_mapping = tm;
                }
            } else if model3d && name == words::MODEL3D_CLIP {
                model3d_clip = self.checked_text_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_CLIP_TIME {
                model3d_clip_time = self.checked_number_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::PAUSED {
                model3d_paused = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if model3d && name == words::MODEL3D_SHADOW {
                model3d_shadow = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if name == words::ANCHOR {
                match &attribute.value.kind {
                    syn::ExprKind::Text(name_text) if primer_plan::is_valid_anchor_name(name_text) => {
                        if overlay {
                            overlay_anchor = Some((name_text.clone(), attribute.value.span));
                        } else {
                            anchor_decl = Some(out::AnchorDecl {
                                span: attribute.value.span,
                                name: name_text.clone(),
                            });
                        }
                    }
                    _ => {
                        if overlay {
                            overlay_anchor_refused = true;
                        }
                        let message = format!(
                            "`{}=` takes a fixed quoted dashed identifier starting with `--`, such as `{}=\"--info\"`",
                            words::ANCHOR,
                            words::ANCHOR
                        );
                        self.refuse(file, attribute.value.span, ids::OVERLAY_ANCHOR_VALUE, message, ids::OVERLAY_ANCHOR_VALUE.remedy());
                    }
                }
            } else if overlay && name == words::PLACEMENT {
                match &attribute.value.kind {
                    syn::ExprKind::Text(word) => match primer_plan::OverlayPlacement::from_keyword(word) {
                        Some(p) => overlay_placement = p,
                        None => {
                            let message = format!(
                                "`{word}` is not a valid overlay placement: write `\"top\"`, `\"bottom\"`, `\"left\"`, or `\"right\"` with optional `-start` or `-end`"
                            );
                            self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                        }
                    },
                    _ => {
                        let message = format!(
                            "`{}=` on an `{}` takes quoted text such as `\"bottom-start\"`",
                            words::PLACEMENT,
                            words::OVERLAY
                        );
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if overlay && name == words::OFFSET {
                let fixed_num: Option<f32> = match &attribute.value.kind {
                    syn::ExprKind::Number(n) if n.is_finite() => Some(*n as f32),
                    syn::ExprKind::Negative(operand) => match operand.kind {
                        syn::ExprKind::Number(n) if n.is_finite() => Some(-(n as f32)),
                        _ => None,
                    },
                    _ => None,
                };
                match fixed_num.filter(|v| v.is_finite()) {
                    Some(v) => overlay_offset = v,
                    None => {
                        let message = format!(
                            "`{}=` on an `{}` takes a fixed finite number of points, such as `{}=8`",
                            words::OFFSET,
                            words::OVERLAY,
                            words::OFFSET
                        );
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if overlay && name == words::FLIP {
                match attribute.value.kind {
                    syn::ExprKind::Boolean(flag) => overlay_flip = flag,
                    _ => {
                        let message = format!("`{}=` on an `{}` takes `true` or `false`", words::FLIP, words::OVERLAY);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if overlay && name == words::TRAP_FOCUS {
                match attribute.value.kind {
                    syn::ExprKind::Boolean(flag) => overlay_trap_focus = flag,
                    _ => {
                        let message = format!("`{}=` on an `{}` takes `true` or `false`", words::TRAP_FOCUS, words::OVERLAY);
                        self.refuse(file, attribute.value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    }
                }
            } else if overlay && name == words::DISMISS_ATTR {
                overlay_dismiss = self.press(component, &attribute.value);
            } else if name == words::FOCUS && focusable_control {
                let mut cx = self.cx(Site::Component(component));
                let before = self.refusals.len();
                let expr = self.expr(&mut cx, &attribute.value, Some(Want::Hint(&Ty::Boolean)));
                if self.refusals.len() == before && !is_poison(&expr.ty) {
                    if expr.ty != Ty::Boolean {
                        let message = format!("`{}=` takes a `{}`, and this is a `{}`", words::FOCUS, words::BOOLEAN, self.show(&expr.ty));
                        self.refuse(file, attribute.value.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
                    } else {
                        focus_ctrl = Some(if self.not_written_out(&expr).is_some() {
                            Content::Bound(expr)
                        } else {
                            Content::Fixed(expr)
                        });
                    }
                }
            } else if name == words::BLUR && focusable_control {
                blur_ctrl = self.press(component, &attribute.value);
            } else if (name == words::FOCUS || name == words::BLUR) && non_focusable_builtin {
                let message = format!(
                    "`{name}=` goes on a focusable control (`input`, `button`, `toggle`, `slider`, `select`), and `{tag}` is not focusable"
                );
                self.refuse(file, attribute.name.span, ids::CONTROL_NOT_FOCUSABLE, message, ids::CONTROL_NOT_FOCUSABLE.remedy());
            } else if self.foreign(file, name, || crate::foreign::attribute(name, attribute.name.span)) {
                // Refused from the table: what it is given is not read, so
                // the one mistake gives the one refusal.
                if (image || video || canvas || shader || model3d || scene3d) && name == "src" {
                    text_on_image = true;
                    refused_shown = true;
                }
            } else if self.table.is_some() && super::router::ROW_WORDS.contains(&name) { // unmetered: three words
                let shown = self.components.get(component).map_or("", |info| info.syntax.name.text.as_str());
                self.row_word_misplaced(file, &attribute.name, &attribute.value, shown);
            } else if let Some(takes) = words::takes(name) {
                if let Some(value) = self.look_value(file, Within::Tag(component), name, takes, &attribute.value) {
                    attributes.push(AttributeDecl { span: attribute.span, name: attribute.name.clone(), value, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() });
                }
            } else if name == words::LABEL {
                // A label refused is refused once, and not again as
                // naming nothing.
                let before = self.refusals.len();
                let value = self.label(component, &attribute.value);
                refused_shown |= self.refusals.len() > before;
                attributes.push(AttributeDecl { span: attribute.span, name: attribute.name.clone(), value, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() });
            } else if name == words::CONTENT_KEY && input {
                self.input_holds(file, attribute.name.span, "words given with `text=`");
            } else if name == words::CONTENT_KEY && (toggle || slider || select) {
                let message = format!("a `{tag}` takes no `{}=` attribute", words::CONTENT_KEY);
                self.refuse(file, attribute.name.span, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
                refused_shown = true;
            } else if name == words::CONTENT_KEY && (image || video || canvas || shader || model3d || scene3d || symbol || svg || is_host_module) {
                // An `image` shows a file, a `canvas` runs a script, a `shader`
                // runs a WGSL file, a `model3d` renders a GLB file, and a
                // `symbol` draws an icon, each named after its tag: none has
                // text to give by name.
                self.unknown_attribute(file, tag, &attribute.name);
                text_on_image = true;
                refused_shown = true;
            } else if name == words::CONTENT_KEY {
                // `text=` is the element's content, given by name.
                let before = self.refusals.len();
                content = Some(self.content(component, file, tag, &attribute.value));
                refused_shown |= self.refusals.len() > before;
            } else if canvas {
                if let Some(loaded) = canvas_loaded.as_ref().filter(|loaded| loaded.analysis.inputs_known) {
                    self.canvas_unknown_input(file, tag, loaded, &attribute.name);
                }
            } else if shader {
                if let Some(loaded) = shader_loaded.as_ref() {
                    self.shader_unknown_input(file, tag, loaded, &attribute.name);
                }
            } else if scene3d {
                if let Some(loaded) = scene3d_loaded.as_ref().filter(|loaded| loaded.cached.analysis.contract_known) {
                    self.scene3d_unknown_input(file, tag, loaded, &attribute.name);
                }
            } else if self.allow_host_modules && is_host_module && library_widget_declared.is_none() {
                if let Some(attr) = self.app_data_attr(component, file, attribute) {
                    app_data_attrs.push(attr);
                }
            } else if !self.unwritten_property(file, &attribute.name) {
                self.unknown_attribute(file, tag, &attribute.name);
            }
        }
        // Its `::` parts: an `input`'s `::placeholder`, whose `color` is
        // the placeholder's, over any its style gives.
        for part in self.meter.each(&element.parts) {
            if self.part_refused(file, part, tag, input, false) {
                continue;
            }
            let rows = self.placeholder_rows(file, Within::Tag(component), &part.attributes);
            if !given.contains_key(words::PLACEHOLDER) {
                let message = format!("this `{}` has no `{}=`, so its `{}{}` colors nothing", words::INPUT, words::PLACEHOLDER, words::PART_MARK, words::PLACEHOLDER);
                self.refuse(file, part.name.span, ids::PLACEHOLDER_UNUSED, message, ids::PLACEHOLDER_UNUSED.remedy());
            }
            for row in self.meter.each(rows) {
                attributes.push(AttributeDecl { span: row.span, name: syn::Name { text: row.name.to_string(), span: row.at }, value: row.value, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() });
            }
        }
        // What it is to a screen reader: its role, then what follows from
        // it, a press and a name for a button, `disabled` and `checked`. A
        // role refused is refused once: what depends on it is not read.
        let mut roles = Some(0);
        if let Some(attribute) = role_at {
            roles = self.role(component, file, tag, attribute, given.contains_key(words::PRESS)).map(|(role, may)| {
                attributes.push(role);
                may
            });
        }
        let disabled = disabled_at.zip(roles).and_then(|(attribute, roles)| self.disabled(component, file, tag, roles, attribute)); // unmetered: one attribute
        let checked = checked_at.zip(roles).and_then(|(attribute, roles)| self.checked(component, file, tag, roles, attribute)); // unmetered: one attribute
        refused_shown |= role_at.is_some() && roles.is_none();
        let condition = checked.as_ref().and_then(|checked| match &checked.value {
            Shown::Bound(expr) | Shown::Fixed(expr) => Some(expr.clone()),
            _ => None,
        });
        attributes.extend(checked); // unmetered: one attribute
        // Each side of a `padding` or `margin` is a longhand of its own,
        // placed apart before the style's parts and choices are worked out.
        // An `svg`'s drawing, and the `label` its `title` gives it.
        let drawing_read = svg.then(|| self.svg_read(component, file, element, &drawn_attributes, given.contains_key(words::LABEL), named));
        if let Some(label) = drawing_read.as_ref().and_then(|read| read.label.clone()) {
            attributes.push(label);
        }
        refused_shown |= drawing_read.as_ref().is_some_and(|read| !read.whole);
        // Its own `color`, which wins over its style's on each side of a
        // choice: what a side with no `::placeholder` fades.
        // unmetered: an element's attributes, each read once
        let own_color = attributes.iter().find(|attribute| attribute.name.text == words::COLOR_PROPERTY).map(|attribute| attribute.value.clone());
        let has_swipe_x = given.contains_key(words::SWIPERIGHT) || given.contains_key(words::SWIPELEFT);
        let has_swipe_y = given.contains_key(words::SWIPEUP) || given.contains_key(words::SWIPEDOWN);
        if has_swipe_x && has_swipe_y {
            let message = format!(
                "this `{tag}` mixes horizontal (`{}`/`{}`) and vertical (`{}`/`{}`) swipe handlers: a draggable element drags along one axis",
                words::SWIPERIGHT,
                words::SWIPELEFT,
                words::SWIPEUP,
                words::SWIPEDOWN
            );
            self.refuse(file, element.tag.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
        }
        let draggable = tag != "scroll" && !input && !toggle && !slider && !select && !option && !progress && (has_swipe_x || has_swipe_y);
        for (attr_name, attr_span) in self.meter.each([
            (words::SWIPE_MODE, swipe_mode_span),
            (words::SWIPE_THRESHOLD, swipe_threshold_span),
            (words::DRAG_CROSS_AXIS, drag_cross_axis_span),
        ]) {
            if let Some(span) = attr_span
                && !draggable
            {
                let message = format!(
                    "`{attr_name}=` goes on an element with `{}=`, `{}=`, `{}=`, or `{}=`, and this `{tag}` has none",
                    words::SWIPERIGHT,
                    words::SWIPELEFT,
                    words::SWIPEUP,
                    words::SWIPEDOWN,
                );
                self.refuse(file, span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            }
        }
        let pressable = !is_run && (given.contains_key(words::PRESS) || tag == words::BUTTON || tag == "scroll" || input || toggle || slider || select || draggable);
        if let Some(choice) = class.as_ref()
            && !pressable
            && self.has_active_part(choice)
        {
            let message = if is_run {
                format!("a text run inside a paragraph cannot take a style with `{}{}`", words::COLON, words::ACTIVE)
            } else {
                format!("this `{tag}` cannot be pressed, so its `{}=` cannot take a style with `{}{}`", words::CLASS, words::COLON, words::ACTIVE)
            };
            self.refuse(file, class_at.unwrap_or(element.tag.span), ids::ACTIVE_NOT_PRESSABLE, message, ids::ACTIVE_NOT_PRESSABLE.remedy());
        }
        let hint = input.then(|| given.contains_key(words::PLACEHOLDER));
        let mut attributes = self.placed(class.as_ref(), attributes, disabled.is_some(), condition.as_ref(), hint, pressable);
        let raw_border_widths = super::look::raw_border_widths_before_fold(self.meter, disabled.as_ref(), &attributes);
        self.borders_resolved(disabled.as_ref(), &mut attributes);
        self.one_transition(file, class_at.unwrap_or(element.tag.span), &mut attributes);
        // A gradient is drawn as it is written: one a choice or a
        // `:disabled` part changes as the view runs is refused here.
        // unmetered: `zip` joins two options, not lists
        self.gradient_held(file, class_at, disabled.as_ref().zip(disabled_at.map(|attribute| attribute.span)), &attributes);
        self.shadow_inset_consistent(file, disabled.as_ref(), &attributes);
        let (run_inherited, run_own_attributes) = if is_run {
            self.apply_run_looks(file, element, class_at, run, &mut attributes)
        } else {
            (Vec::new(), Vec::new())
        };
        if let Some(choice) = class.as_ref().filter(|_| input) {
            self.hint_chosen(file, choice, own_color.as_ref(), disabled.as_ref(), class_at, &mut attributes);
        }
        if class.is_some() && pressable {
            self.active_bg_chosen(&mut attributes);
        }
        if class.is_some() {
            self.hover_colors_chosen(&mut attributes);
        }
        let words_and_runs = !is_run && tag == words::TEXT && given.contains_key(words::CONTENT_KEY) && !element.children.is_empty();
        let paragraph = !is_run && tag == words::TEXT && !given.contains_key(words::CONTENT_KEY) && !element.children.is_empty();
        // The face its text draws in, from its `font-family`, its
        // `font-style` and its `font-weight`; the first two leave its
        // attributes. It shows text as [`ElementDecl::shows_text`] says,
        // its content or an `input`'s
        // value, read from what is written: the element is not checked
        // yet, and an `input` refused for another mistake shows its value
        // all the same. A paragraph's own text looks move into its runs
        // before each run chooses its face.
        let shows_text = input || select || option || paragraph || is_run || (!image && !video && !canvas && !scene3d && !symbol && !svg && !toggle && !slider && !progress && !is_host_module && given.contains_key(words::CONTENT_KEY));
        // Its `font`, one of the phone's text styles, gives its size and
        // its weight where nothing else does, before its face is chosen by
        // that weight.
        self.text_style(file, element, shows_text, &mut attributes);
        // The face's family and slant as given, which the face is chosen
        // from and which leave the attributes.
        let face_from: Vec<AttributeDecl> =
            self.meter.each(attributes.iter()).filter(|attribute| [words::FONT_FAMILY, words::FONT_STYLE].contains(&attribute.name.text.as_str())).cloned().collect();
        let mut inherited = None;
        let face = if paragraph {
            inherited = Some(self.take_paragraph_looks(file, element, disabled.as_ref(), &mut attributes));
            out::FaceDecl::UPRIGHT
        } else {
            self.face(file, element, shows_text, is_run, disabled.as_ref(), &mut attributes)
        };
        if is_run {
            self.finish_run(file, element, refused_shown, &mut content);
        }
        // A box is keyed by the look's properties; an `svg` passes a part's
        // paint to its parts too (`svg.part_property`).
        let keyed_as = if svg { KeyedOn::Svg } else { KeyedOn::Box };
        let scroll_timeline = scroll_timeline_at.and_then(|attribute| self.scroll_timeline(file, tag, attribute, scroll_axis));
        let drag_place = if tag == "scroll" {
            super::motion::DragPlace::Scroll
        } else if input {
            super::motion::DragPlace::Input
        } else if has_swipe_x && !has_swipe_y {
            super::motion::DragPlace::Swipeable(out::FollowAxis::X)
        } else if has_swipe_y && !has_swipe_x {
            super::motion::DragPlace::Swipeable(out::FollowAxis::Y)
        } else {
            super::motion::DragPlace::Plain
        };
        let drag_timeline = drag_timeline_at.and_then(|attribute| self.drag_timeline(file, tag, attribute, drag_place));
        let followed = animation_timeline_at.is_some();
        let timeline = animation_timeline_at.and_then(|attribute| self.animation_timeline(file, attribute, animation_at.is_some()));
        let range = animation_range_at.and_then(|attribute| self.animation_range(file, attribute, followed));
        let follow = match (timeline, animation_range_at.is_some(), range) {
            (Some((span, name)), false, _) => Some(out::Follow {
                span,
                name,
                source: Span::default(),
                axis: out::FollowAxis::Y,
                unit: out::FollowRangeUnit::Fraction,
                range_start: 0.0,
                range_end: 1.0,
                default_range: true,
            }),
            (Some((span, name)), true, Some((unit, range_start, range_end))) => Some(out::Follow {
                span,
                name,
                source: Span::default(),
                axis: out::FollowAxis::Y,
                unit,
                range_start,
                range_end,
                default_range: false,
            }),
            _ => None,
        };
        let graphics_contract = if let Some(loaded) = shader_loaded.as_ref() {
            Some(super::GraphicsContract::Shader {
                path: loaded.path.clone(),
                analysis: Rc::clone(&loaded.analysis),
            })
        } else if model3d_source.is_some() {
            Some(super::GraphicsContract::Model3d)
        } else {
            scene3d_loaded.as_ref().map(|loaded| super::GraphicsContract::Scene3d {
                script: loaded.script.clone(),
                analysis: Rc::clone(&loaded.cached.analysis),
            })
        };
        let is_graphics = graphics_contract.is_some();
        if let Some(contract) = graphics_contract.as_ref() {
            self.graphics_contracts.insert(element.span, contract.clone());
        }
        let mut graphics_keys: Vec<out::GraphicsKeyJoin> = Vec::new();
        let animation = animation_at
            .and_then(|attribute| self.animation_for(file, attribute, tag, id.as_ref().map(|id| id.text.as_str()), followed, follow, is_graphics))
            .filter(|animation| {
                if let Some(contract) = graphics_contract.as_ref() {
                    if let Some(join) = self.check_graphics_animation(
                        file,
                        element.span,
                        id.as_ref().map(|i| i.text.as_str()),
                        contract,
                        animation,
                        true,
                        &graphics_keys,
                    ) {
                        graphics_keys.push(join);
                        true
                    } else {
                        false
                    }
                } else {
                    self.animation_fits(file, animation, tag, keyed_as)
                }
            });
        let enter_animation = enter_animation_at
            .and_then(|attribute| self.enter_animation(file, attribute, tag, id.as_ref().map(|id| id.text.as_str()), is_graphics))
            .filter(|animation| {
                if let Some(contract) = graphics_contract.as_ref() {
                    if let Some(join) = self.check_graphics_animation(
                        file,
                        element.span,
                        id.as_ref().map(|i| i.text.as_str()),
                        contract,
                        animation,
                        true,
                        &graphics_keys,
                    ) {
                        graphics_keys.push(join);
                        true
                    } else {
                        false
                    }
                } else {
                    self.animation_fits(file, animation, tag, keyed_as)
                }
            });
        let exit_animation = exit_animation_at
            .and_then(|attribute| self.exit_animation(file, attribute, tag, id.as_ref().map(|id| id.text.as_str()), is_graphics))
            .filter(|animation| {
                if let Some(contract) = graphics_contract.as_ref() {
                    if let Some(join) = self.check_graphics_animation(
                        file,
                        element.span,
                        id.as_ref().map(|i| i.text.as_str()),
                        contract,
                        animation,
                        true,
                        &graphics_keys,
                    ) {
                        graphics_keys.push(join);
                        true
                    } else {
                        false
                    }
                } else {
                    self.animation_fits(file, animation, tag, keyed_as)
                }
            });
        let animationend = animationend.and_then(|(at, ends)| self.animation_ended(file, at, ends?, animation_at.is_some(), followed, animation.as_ref()));
        let animationcue = animationcue.and_then(|(at, cued)| self.animation_cued(file, at, cued?, animation_at.is_some(), followed, animation.as_ref()));
        let has_transition = self.meter.each(&attributes).any(|a| a.name.text == words::TRANSITION);
        let transitionend = transitionend_at.and_then(|(at, ends)| {
            if !has_transition {
                let message = format!("`{}=` requires a `{}=` on this element", words::TRANSITIONEND, words::TRANSITION);
                self.refuse(file, at, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
                return None;
            }
            ends
        });
        let _ = (animation_at, enter_animation_at);
        if !stack {
            self.pins_outside_stack(file, element, &attributes);
        }
        if image && element.content.is_none() && !text_on_image {
            let message = format!("this `{tag}` names no file: an `{tag}` shows a file of the Experience's folder, its path quoted after the tag");
            self.refuse(file, element.tag.span, ids::IMAGE_SOURCE, message, ids::IMAGE_SOURCE.remedy());
            refused_shown = true;
        }
        if video && element.content.is_none() && !text_on_image {
            let message = format!("this `{tag}` names no file: a `{tag}` shows a file of the Experience's folder, its path quoted after the tag");
            self.refuse(file, element.tag.span, ids::VIDEO_SOURCE, message, ids::VIDEO_SOURCE.remedy());
            refused_shown = true;
        }
        if canvas && element.content.is_none() && !text_on_image {
            let message = format!("this `{tag}` names no script: a `{tag}` runs a `.luau` drawing script, its path quoted after the tag");
            self.refuse(file, element.tag.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            refused_shown = true;
        }
        if shader && element.content.is_none() && !text_on_image {
            let message = format!("this `{tag}` names no shader: a `{tag}` runs a `.wgsl` file, its path quoted after the tag");
            self.refuse(file, element.tag.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            refused_shown = true;
        }
        if model3d && element.content.is_none() && !text_on_image {
            let message = format!("this `{tag}` names no 3D model: a `{tag}` renders a `.glb` file, its path quoted after the tag");
            self.refuse(file, element.tag.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            refused_shown = true;
        }
        if scene3d && element.content.is_none() && !text_on_image {
            let message = format!("this `{tag}` names no script: a `{tag}` runs a `.luau` 3D scene script, its path quoted after the tag");
            self.refuse(file, element.tag.span, ids::SCENE3D_SOURCE, message, ids::SCENE3D_SOURCE.remedy());
            refused_shown = true;
        }
        if symbol && element.content.is_none() && !text_on_image {
            let message = format!("This `{tag}` names no icon: write its name in quotes after the tag, such as `{tag} \"close\"`.");
            self.refuse(file, element.tag.span, ids::SYMBOL_UNKNOWN, message, ids::SYMBOL_UNKNOWN.remedy());
            refused_shown = true;
        }
        if element.children.first().is_some() && symbol {
            // Refused at its name, the place a `symbol`'s mistakes are.
            let at = element.content.as_ref().map_or(element.tag.span, |written| written.span);
            self.refuse(file, at, ids::SYMBOL_UNKNOWN, format!("A `{tag}` holds nothing."), ids::SYMBOL_UNKNOWN.remedy());
        }
        // Its box, from its `width` and `height` as placed, its style's
        // among them, and the drawing's shape.
        let sized = drawing.and_then(|drawing| self.symbol_sized(file, element, drawing, &attributes));
        let svg = drawing_read.and_then(|read| self.svg_decl(component, file, element, read, &attributes));
        if let Some(first) = element.children.first().filter(|_| image) {
            let message = format!("this `{tag}` holds `{}` beneath it, and an `{tag}` holds nothing: it shows its picture", node_word(first).1);
            self.refuse(file, element.tag.span, ids::IMAGE_CHILDREN, message, ids::IMAGE_CHILDREN.remedy());
        }
        if let Some(first) = element.children.first().filter(|_| video) {
            let message = format!("this `{tag}` holds `{}` beneath it, and a `{tag}` holds nothing: it plays its file", node_word(first).1);
            self.refuse(file, element.tag.span, ids::VIDEO_CHILDREN, message, ids::VIDEO_CHILDREN.remedy());
        }
        if let Some(first) = element.children.first().filter(|_| canvas) {
            let message = format!("this `{tag}` holds `{}` beneath it, and a `{tag}` holds nothing: its script draws its box", node_word(first).1);
            self.refuse(file, element.tag.span, ids::CANVAS_CHILDREN, message, ids::CANVAS_CHILDREN.remedy());
        }
        if let Some(first) = element.children.first().filter(|_| shader) {
            let message = format!("this `{tag}` holds `{}` beneath it, and a `{tag}` holds nothing: its shader draws its box", node_word(first).1);
            self.refuse(file, element.tag.span, ids::CANVAS_CHILDREN, message, ids::CANVAS_CHILDREN.remedy());
        }
        if let Some(first) = element.children.first().filter(|_| model3d) {
            let message = format!("this `{tag}` holds `{}` beneath it, and a `{tag}` holds nothing: its 3D model draws its box", node_word(first).1);
            self.refuse(file, element.tag.span, ids::CANVAS_CHILDREN, message, ids::CANVAS_CHILDREN.remedy());
        }
        if scene3d
            && let Some(first) = self.meter.each(&element.children).find(|child| {
                !matches!(
                    child,
                    syn::Node::Element(child_el)
                        if self.library_tag_of(component, child_el).is_some_and(|declared| self.is_shader_effect_tag(declared))
                )
            })
        {
            let message = format!(
                "this `{tag}` holds `{}` beneath it, and a `{tag}` holds no UI children: its 3D scene draws its box (only `{}` may be nested)",
                node_word(first).1,
                crate::library::SHADER_EFFECT,
            );
            self.refuse(file, element.tag.span, ids::SCENE3D_CHILDREN, message, ids::SCENE3D_CHILDREN.remedy());
        }
        if let Some(first) = element.children.first().filter(|_| input) {
            let (at, word) = node_word(first);
            self.input_holds(file, at, &format!("`{word}` beneath it"));
        }
        if let Some(first) = element.children.first().filter(|_| toggle || slider || option || progress) {
            let (at, word) = node_word(first);
            let message = format!("this `{tag}` holds `{word}` beneath it, and a `{tag}` holds nothing");
            self.refuse(file, at, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
        }
        if let Some(widget_idx) = library_widget_declared {
            let prop_count = self.tags.get(widget_idx).map_or(0, |info| info.widget_props.len());
            let mut missing_props: Vec<String> = Vec::new();
            for prop_i in self.meter.each(0..prop_count) {
                if let Some(field) = self.tags.get(widget_idx).and_then(|info| info.widget_props.get(prop_i))
                    && !matches!(field.ty, Ty::Optional(_))
                    && !given.contains_key(field.name.text.as_str())
                {
                    missing_props.push(field.name.text.clone());
                }
            }
            for prop_name in self.meter.each(missing_props) {
                let display_tag = element.tag.text.as_str();
                let message = format!(
                    "this `{display_tag}` is missing required attribute `{prop_name}=`"
                );
                self.refuse(
                    file,
                    element.tag.span,
                    ids::TAG_MISSING,
                    message,
                    ids::TAG_MISSING.remedy(),
                );
            }
        }
        if let Some(first) = element.children.first().filter(|_| is_host_module) {
            let (at, word) = node_word(first);
            let display_tag = element.tag.text.as_str();
            let message = format!("this `{display_tag}` host module holds `{word}` beneath it, and a host module holds nothing");
            self.refuse(file, at, ids::CONTROL_CHILDREN, message, ids::CONTROL_CHILDREN.remedy());
        }
        if let (Some((_, at, _)), None) = (&app_command, &app_command_for) {
            let message = format!("`{}=` requires `{}=` on the same element", words::app::COMMAND, words::app::COMMAND_FOR);
            self.refuse(file, *at, ids::VIEW_UNKNOWN_ATTRIBUTE, message, ids::VIEW_UNKNOWN_ATTRIBUTE.remedy());
        }
        if let (Some((_, at, _)), None) = (&app_command_for, &app_command) {
            let message = format!("`{}=` requires `{}=` on the same element", words::app::COMMAND_FOR, words::app::COMMAND);
            self.refuse(file, *at, ids::VIEW_UNKNOWN_ATTRIBUTE, message, ids::VIEW_UNKNOWN_ATTRIBUTE.remedy());
        }
        let resolved_appearance = if takes_appearance {
            Some(appearance_val.unwrap_or(if input { Appearance::Platform } else { Appearance::Custom }))
        } else {
            None
        };
        self.inputs |= input || toggle || slider || select || (tag == words::BUTTON && resolved_appearance == Some(Appearance::Platform));
        let has_non_blank_label = given.contains_key(words::LABEL)
            && !self.meter.each(&attributes).any(|attribute| {
                attribute.name.text == words::LABEL && matches!(&attribute.value, Shown::Bound(expr) | Shown::Fixed(expr) if expr.words() == out::Words::Blank)
            });
        let input_decl = if input {
            let value = self.input_value(component, file, element, value_at);
            if change.is_none() && !given.contains_key(primer_plan::property::words::CHANGE) {
                let message = format!("this `{tag}` has no `{}=`: what the person types reaches no state", primer_plan::property::words::CHANGE);
                self.refuse(file, element.tag.span, ids::INPUT_CHANGE, message, ids::INPUT_CHANGE.remedy());
            }
            if !has_non_blank_label {
                let message = format!("this `{tag}` has no `{}=`: a screen reader has nothing to say for it", words::LABEL);
                self.refuse(file, element.tag.span, ids::INPUT_UNNAMED, message, ids::INPUT_UNNAMED.remedy());
            }
            let whole = (change.is_some() || !given.contains_key(primer_plan::property::words::CHANGE)) && (submit.is_some() || !given.contains_key(primer_plan::property::words::SUBMIT));
            value
                .filter(|_| whole && self.refusals.len() == refused_before)
                .map(|value| InputDecl {
                    value,
                    change: change.take(),
                    submit,
                    placeholder: placeholder.take(),
                    maxlength: maxlength.unwrap_or(words::MAXLENGTH_MOST),
                    kind: kind.unwrap_or_default(),
                    autofocus,
                    autocomplete: autocomplete.unwrap_or_default(),
                    return_key: return_key.unwrap_or_default(),
                    appearance: resolved_appearance.unwrap_or(Appearance::Platform),
                })
        } else {
            None
        };
        let toggle_decl = if toggle {
            if !has_non_blank_label {
                let message = format!("this `{tag}` has no `{}=`: a screen reader has nothing to say for it", words::LABEL);
                self.refuse(file, element.tag.span, ids::CONTROL_NO_LABEL, message, ids::CONTROL_NO_LABEL.remedy());
            }
            let checked_content = match condition.as_ref() {
                Some(expr) => Some(if self.not_written_out(expr).is_some() { Content::Bound(expr.clone()) } else { Content::Fixed(expr.clone()) }),
                None => {
                    if checked_at.is_none() {
                        let message = format!("this `{tag}` has no `{}=`: nothing says whether it is on", words::CHECKED);
                        self.refuse(file, element.tag.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
                    }
                    None
                }
            };
            let whole = change.is_some() || !given.contains_key(primer_plan::property::words::CHANGE);
            checked_content
                .filter(|_| whole && self.refusals.len() == refused_before)
                .map(|checked| ToggleDecl {
                    checked,
                    change: change.take(),
                    appearance: resolved_appearance.unwrap_or(Appearance::Custom),
                })
        } else {
            None
        };
        let scroll_decl = if tag == "scroll" {
            let mut scroll_ok = true;
            if scroll_snap != out::ScrollSnap::None && scroll_axis == out::ScrollAxis::Both {
                let at = scroll_snap_span.unwrap_or(element.tag.span);
                let message = format!("`{}=` on a `scroll` works with `axis=\"x\"` or `axis=\"y\"`, not `axis=\"both\"`", words::SCROLL_SNAP);
                self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                scroll_ok = false;
            }
            if let Some(at) = scroll_snap_align_span
                && scroll_snap == out::ScrollSnap::None
            {
                let message = format!("`{}=` on a `scroll` requires `{}=\"page\"` or `{}=\"item\"`", words::SCROLL_SNAP_ALIGN, words::SCROLL_SNAP, words::SCROLL_SNAP);
                self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                scroll_ok = false;
            }
            if let Some(attr) = scroll_index_at
                && scroll_snap == out::ScrollSnap::None
            {
                let message = format!("`{}=` on a `scroll` requires `{}=\"page\"` or `{}=\"item\"`", words::SCROLL_INDEX, words::SCROLL_SNAP, words::SCROLL_SNAP);
                self.refuse(file, attr.name.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
                scroll_ok = false;
            }
            if let Some(at) = scroll_change_span
                && scroll_snap == out::ScrollSnap::None
            {
                let message = format!("`{}=` on a `scroll` requires `{}=\"page\"` or `{}=\"item\"`", primer_plan::property::words::CHANGE, words::SCROLL_SNAP, words::SCROLL_SNAP);
                self.refuse(file, at, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
                scroll_ok = false;
            }
            if scroll_index_at.is_some()
                && let Some(attr) = scroll_to_at
            {
                let message = format!("a `scroll` takes `{}=` or `{}=`, not both", words::SCROLL_INDEX, words::SCROLL_TO);
                self.refuse(file, attr.name.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
                scroll_ok = false;
            }
            if let Some(attr) = scroll_to_at
                && scroll_axis == out::ScrollAxis::Both
            {
                let message = format!("`{}=` on a `scroll` works with `axis=\"x\"` or `axis=\"y\"`, not `axis=\"both\"`", words::SCROLL_TO);
                self.refuse(file, attr.name.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
                scroll_ok = false;
            }
            let scroll_index = match scroll_index_at {
                Some(attr) => self.control_number(component, file, attr.name.span, tag, words::SCROLL_INDEX, Some(attr), true),
                None => None,
            };
            let scroll_to = match scroll_to_at {
                Some(attr) => self.control_number(component, file, attr.name.span, tag, words::SCROLL_TO, Some(attr), true),
                None => None,
            };
            let scroll_change = change.take();
            let has_any = scroll_snap != out::ScrollSnap::None
                || scroll_index.is_some()
                || scroll_change.is_some()
                || scroll_to.is_some();
            (scroll_ok && has_any).then(|| out::ScrollControlDecl {
                snap: scroll_snap,
                snap_align: scroll_snap_align,
                index: scroll_index,
                change: scroll_change,
                scroll_to,
            })
        } else {
            None
        };
        let slider_decl = if slider {
            if !has_non_blank_label {
                let message = format!("this `{tag}` has no `{}=`: a screen reader has nothing to say for it", words::LABEL);
                self.refuse(file, element.tag.span, ids::CONTROL_NO_LABEL, message, ids::CONTROL_NO_LABEL.remedy());
            }
            let value = self.control_number(component, file, element.tag.span, tag, primer_plan::property::words::VALUE, value_at, true);
            let min = match min_at {
                Some(attr) => self.control_number(component, file, attr.name.span, tag, words::MIN, Some(attr), true),
                None => Some(Content::Fixed(out::Expr { span: element.tag.span, ty: Ty::Number, kind: out::ExprKind::Number(0.0) })),
            };
            let max = match max_at {
                Some(attr) => self.control_number(component, file, attr.name.span, tag, words::MAX, Some(attr), true),
                None => Some(Content::Fixed(out::Expr { span: element.tag.span, ty: Ty::Number, kind: out::ExprKind::Number(100.0) })),
            };
            let step = match step_at {
                Some(attr) => self.control_number(component, file, attr.name.span, tag, words::STEP, Some(attr), true),
                None => None,
            };
            if let (Some(min_c), Some(max_c)) = (&min, &max)
                && let (Some(lo), Some(hi)) = (const_number(min_c.expr()), const_number(max_c.expr()))
                && lo >= hi
            {
                let at = max_at.map_or(element.tag.span, |a| a.name.span);
                let message = format!("on a `{tag}`, `{}` ({lo}) must be less than `{}` ({hi})", words::MIN, words::MAX);
                self.refuse(file, at, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            }
            if let Some(step_c) = &step
                && let Some(s) = const_number(step_c.expr())
                && s <= 0.0
            {
                let at = step_at.map_or(element.tag.span, |a| a.value.span);
                let message = format!("on a `{tag}`, `{}` must be greater than 0", words::STEP);
                self.refuse(file, at, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            }
            let whole = change.is_some() || !given.contains_key(primer_plan::property::words::CHANGE);
            match (value, min, max) {
                (Some(value), Some(min), Some(max)) if whole && self.refusals.len() == refused_before => Some(SliderDecl {
                    value,
                    min,
                    max,
                    step,
                    change: change.take(),
                    appearance: resolved_appearance.unwrap_or(Appearance::Custom),
                }),
                _ => None,
            }
        } else {
            None
        };
        let select_decl = if select {
            if !has_non_blank_label {
                let message = format!("this `{tag}` has no `{}=`: a screen reader has nothing to say for it", words::LABEL);
                self.refuse(file, element.tag.span, ids::CONTROL_NO_LABEL, message, ids::CONTROL_NO_LABEL.remedy());
            }
            let value = self.control_string(component, file, element.tag.span, tag, primer_plan::property::words::VALUE, value_at);
            let whole = change.is_some() || !given.contains_key(primer_plan::property::words::CHANGE);
            value
                .filter(|_| whole && self.refusals.len() == refused_before)
                .map(|value| SelectDecl {
                    value,
                    placeholder: placeholder.take(),
                    change: change.take(),
                    appearance: resolved_appearance.unwrap_or(Appearance::Custom),
                })
        } else {
            None
        };
        let option_decl = if option {
            let value = self.control_string(component, file, element.tag.span, tag, primer_plan::property::words::VALUE, value_at);
            let label_from_attr = self.meter.each(&attributes).find(|a| a.name.text == words::LABEL).and_then(|a| match &a.value {
                Shown::Fixed(expr) => Some(Content::Fixed(expr.clone())),
                Shown::Bound(expr) => Some(Content::Bound(expr.clone())),
                _ => None,
            });
            let opt_label = content.take().or(label_from_attr);
            if opt_label.is_none() && !refused_shown {
                let message = format!("this `{tag}` has no label text: write its text after `value=`, or give it `label=`");
                self.refuse(file, element.tag.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            }
            match (value, opt_label) {
                (Some(value), Some(label)) if self.refusals.len() == refused_before => Some(OptionDecl { value, label }),
                _ => None,
            }
        } else {
            None
        };
        let progress_decl = if progress {
            if !has_non_blank_label {
                let message = format!("this `{tag}` has no `{}=`: a screen reader has nothing to say for it", words::LABEL);
                self.refuse(file, element.tag.span, ids::CONTROL_NO_LABEL, message, ids::CONTROL_NO_LABEL.remedy());
            }
            let value = self.control_number(component, file, element.tag.span, tag, primer_plan::property::words::VALUE, value_at, true);
            let max = match max_at {
                Some(attr) => self.control_number(component, file, attr.name.span, tag, words::MAX, Some(attr), true),
                None => Some(Content::Fixed(out::Expr { span: element.tag.span, ty: Ty::Number, kind: out::ExprKind::Number(100.0) })),
            };
            if let Some(max_c) = &max
                && let Some(hi) = const_number(max_c.expr())
                && hi <= 0.0
            {
                let at = max_at.map_or(element.tag.span, |a| a.value.span);
                let message = format!("on a `{tag}`, `{}` must be greater than 0", words::MAX);
                self.refuse(file, at, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            }
            match (value, max) {
                (Some(value), Some(max)) if self.refusals.len() == refused_before => Some(ProgressDecl { value, max }),
                _ => None,
            }
        } else {
            None
        };
        let scheme = scheme.map(|(scheme, _)| scheme);
        let image_fit = fit.unwrap_or_default();
        let picture = picture.map(|(path, width, height)| Picture { path, width, height, fit: image_fit });
        let picture_choices = picture_choices.map(|(expr, choices)| PictureChoices {
            expr,
            choices: self
                .meter
                .each(choices)
                .enumerate()
                .map(|(index, (path, width, height))| PictureChoice {
                    key: format!("picture:{index}"),
                    picture: Picture { path, width, height, fit: image_fit },
                })
                .collect(),
        });
        let runtime_picture = runtime_picture.map(|expr| RuntimePicture { expr, fit: image_fit });
        if video && autoplay_span.is_some() && let Some(paused_at) = paused_span {
            let message = format!(
                "`{}` and `{}` cannot both be written on the same `{}`: `{}` owns both initial and live playback state",
                words::AUTOPLAY,
                words::PAUSED,
                words::VIDEO,
                words::PAUSED,
            );
            self.refuse(file, paused_at, ids::VIDEO_AUTOPLAY_PAUSED, message, ids::VIDEO_AUTOPLAY_PAUSED.remedy());
        }
        let video = clip.map(|source| Video {
            source,
            poster,
            autoplay,
            paused,
            muted,
            looping,
            volume,
            audio,
            playback_rate,
            current_time,
            ended: video_ended,
            pause: video_pause,
            playing: video_playing,
            timeupdate: video_timeupdate,
            durationchange: video_durationchange,
            fit: image_fit,
        });
        let canvas = canvas_loaded.map(|loaded| {
            let mut events = Vec::new();
            for ev in self.meter.each(&loaded.analysis.events) {
                events.push(Scene3dEvent {
                    name: ev.name.clone(),
                    kind: ev.kind,
                    action: canvas_event_actions.remove(ev.name.as_str()),
                });
            }
            Canvas {
                script: loaded.script,
                shaders: Arc::clone(&loaded.analysis.unique_shaders),
                audio_processors: loaded.audio_processors,
                inputs: canvas_inputs,
                events,
                has_haptics: loaded.analysis.has_haptics,
            }
        });
        let shader_geometry = {
            let mut geom = match shader_geometry_explicit {
                Some(g) => g,
                None if shader_vertices_override.is_some() || shader_instances_override.is_some() => {
                    ShaderGeometry::Custom { vertices: 3, instances: 1 }
                }
                None if shader_cols_override.is_some() || shader_rows_override.is_some() => {
                    ShaderGeometry::Grid { columns: 16, rows: 16 }
                }
                None => ShaderGeometry::Quad,
            };
            if let Some((cols, span)) = shader_cols_override {
                match &mut geom {
                    ShaderGeometry::Grid { columns, .. } => *columns = cols,
                    _ => self.refuse(
                        file,
                        span,
                        ids::TAG_VALUE,
                        "`columns=` requires `geometry=\"grid\"`".to_owned(),
                        ids::TAG_VALUE.remedy(),
                    ),
                }
            }
            if let Some((rows, span)) = shader_rows_override {
                match &mut geom {
                    ShaderGeometry::Grid { rows: r, .. } => *r = rows,
                    _ => self.refuse(
                        file,
                        span,
                        ids::TAG_VALUE,
                        "`rows=` requires `geometry=\"grid\"`".to_owned(),
                        ids::TAG_VALUE.remedy(),
                    ),
                }
            }
            if let Some((verts, span)) = shader_vertices_override {
                match &mut geom {
                    ShaderGeometry::Custom { vertices, .. } => *vertices = verts,
                    _ => self.refuse(
                        file,
                        span,
                        ids::TAG_VALUE,
                        "`vertices=` requires `geometry=\"custom\"`".to_owned(),
                        ids::TAG_VALUE.remedy(),
                    ),
                }
            }
            if let Some((insts, span)) = shader_instances_override {
                match &mut geom {
                    ShaderGeometry::Custom { instances, .. } => *instances = insts,
                    _ => self.refuse(
                        file,
                        span,
                        ids::TAG_VALUE,
                        "`instances=` requires `geometry=\"custom\"`".to_owned(),
                        ids::TAG_VALUE.remedy(),
                    ),
                }
            }
            if let ShaderGeometry::Custom { vertices, instances } = geom {
                let total = u64::from(vertices).saturating_mul(u64::from(instances));
                if total > 1_000_000 {
                    let span = shader_instances_override
                        .or(shader_vertices_override)
                        .map_or(element.tag.span, |(_, s)| s);
                    self.refuse(
                        file,
                        span,
                        ids::CANVAS_INPUT_VALUE,
                        format!(
                            "custom shader draw exceeds the 1,000,000 vertex invocation limit (`vertices={vertices}` × `instances={instances}` = {total})"
                        ),
                        ids::CANVAS_INPUT_VALUE.remedy(),
                    );
                }
            }
            geom
        };
        let shader = shader_loaded.map(|loaded| Shader {
            path: loaded.path,
            geometry: shader_geometry,
            paused: shader_paused,
            time_scale: shader_time_scale,
            feedback: shader_feedback,
            depth: shader_depth,
            resolution_scale: shader_resolution_scale,
            inputs: shader_inputs,
        });
        let model3d = model3d_source.map(|source| Model3d {
            source,
            yaw: model3d_yaw,
            pitch: model3d_pitch,
            distance: model3d_distance,
            fov: model3d_fov,
            orbit: model3d_orbit,
            auto_rotate: model3d_auto_rotate,
            environment: model3d_environment,
            exposure: model3d_exposure,
            tone_mapping: model3d_tone_mapping,
            clip: model3d_clip,
            clip_time: model3d_clip_time,
            paused: model3d_paused,
            shadow: model3d_shadow,
        });
        let scene3d = scene3d_loaded.map(|loaded| {
            let mut events = Vec::new();
            for ev in self.meter.each(&loaded.cached.analysis.events) {
                events.push(Scene3dEvent {
                    name: ev.name.clone(),
                    kind: ev.kind,
                    action: scene3d_event_actions.remove(ev.name.as_str()),
                });
            }
            for input_name in self.meter.each(loaded.cached.analysis.unique_audio_input_refs.iter()) {
                if !scene3d_attempted_inputs.contains(input_name.as_str()) {
                    let message = format!(
                        "this `{tag}` script calls `scene:audio(self.{input_name})`, so `{input_name}=...` must be bound to an audio path or media audio address",
                    );
                    self.refuse(file, element.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                }
            }
            let audio: Arc<[String]> = if scene3d_extra_audio.is_empty() {
                Arc::clone(&loaded.cached.audio)
            } else {
                let mut merged: Vec<String> = self.meter.each(loaded.cached.audio.iter()).cloned().collect();
                let mut seen: HashSet<String> = self.meter.each(&merged).cloned().collect();
                for path in self.meter.each(scene3d_extra_audio) {
                    if seen.insert(path.clone()) {
                        merged.push(path);
                    }
                }
                merged.into()
            };
            Box::new(Scene3d {
                script: loaded.script,
                paused: scene3d_paused,
                time_scale: scene3d_time_scale,
                environment: scene3d_environment,
                exposure: scene3d_exposure,
                tone_mapping: scene3d_tone_mapping,
                shadow: scene3d_shadow,
                resolution_scale: scene3d_resolution_scale,
                reduce_motion: scene3d_reduce_motion,
                inputs: scene3d_inputs,
                events,
                models: Arc::clone(&loaded.cached.models),
                materials: Arc::clone(&loaded.cached.materials),
                images: loaded.cached.images.clone(),
                audio,
                audio_processors: Arc::clone(&loaded.cached.audio_processors),
                has_haptics: loaded.cached.analysis.has_haptics,
            })
        });
        let (popover, popover_span) = match app_popover {
            Some((mode, span)) => (Some(mode), Some(span)),
            None => (None, None),
        };
        let (popover_target, popover_target_span) = match app_popover_target {
            Some((target, span)) => (Some(target), Some(span)),
            None => (None, None),
        };
        let (command_for, command_for_span) = match app_command_for {
            Some((id, _, span)) => (Some(id), Some(span)),
            None => (None, None),
        };
        let (command, command_span) = match app_command {
            Some((cmd, _, span)) => (Some(cmd), Some(span)),
            None => (None, None),
        };
        let is_host_module = host_module_tag.is_some();
        let app_decl = out::AppElementDecl {
            host_module_tag,
            host_module_is_widget: library_widget_declared.is_some(),
            hatch: app_hatch,
            popover,
            popover_span,
            popover_target,
            popover_target_span,
            command_for,
            command_for_span,
            command,
            command_span,
            data_attrs: app_data_attrs,
            events: app_events,
        };
        let overlay_decl = if overlay {
            match overlay_anchor {
                Some((anchor_name, anchor_span_attr)) => Some(out::OverlayDecl {
                    anchor_span_attr,
                    anchor_name,
                    anchor_element_span: Span::default(),
                    placement: overlay_placement,
                    offset: overlay_offset,
                    flip: overlay_flip,
                    trap_focus: overlay_trap_focus,
                    dismiss: overlay_dismiss,
                }),
                None => {
                    if !overlay_anchor_refused {
                        let message = format!(
                            "an `{}` must name its anchor with `{}=\"--name\"`",
                            words::OVERLAY,
                            words::ANCHOR
                        );
                        self.refuse(file, element.tag.span, ids::OVERLAY_ANCHOR_VALUE, message, ids::OVERLAY_ANCHOR_VALUE.remedy());
                    }
                    None
                }
            }
        } else {
            None
        };
        let app = (!app_decl.is_empty()).then(|| Box::new(app_decl));
        let decl = Box::new(ElementDecl {
            span: element.span,
            tag: syn::Name {
                text: if is_host_module {
                    element.tag.text.clone()
                } else {
                    tag.to_owned()
                },
                span: element.tag.span,
            },
            id,
            shared_element,
            content,
            attributes,
            class: class_at,
            disabled,
            press,
            swiperight,
            swipeleft,
            swipeup,
            swipedown,
            swipe_mode,
            swipe_threshold,
            drag_cross_axis,
            scroll_axis,
            scroll: scroll_decl,
            input: input_decl,
            toggle: toggle_decl,
            slider: slider_decl,
            select: select_decl,
            option: option_decl,
            progress: progress_decl,
            appearance: resolved_appearance,
            scheme,
            status_bar,
            home_bar,
            picture,
            picture_placeholder,
            picture_choices,
            runtime_picture,
            video,
            canvas,
            shader,
            shader_effects: Vec::new(),
            shader_paint: None,
            model3d,
            scene3d,
            symbol: sized,
            svg,
            part: None,
            face,
            face_from,
            raw_border_widths,
            run_inherited,
            run_own_attributes,
            animation,
            enter_animation,
            exit_animation,
            animationend,
            animationcue,
            transitionend,
            scroll_timeline,
            drag_timeline,
            anchor: anchor_decl,
            overlay: overlay_decl,
            focus: focus_ctrl,
            blur: blur_ctrl,
            roles: roles.unwrap_or(0),
            run: is_run,
            joins: Vec::new(),
            exit_joins: Vec::new(),
            graphics_keys,
            children: Vec::new(),
            tags: Vec::new(),
            app,
        });
        Some(CheckedElement { file, tag, is_run, paragraph, words_and_runs, refused_shown, inherited, decl })
    }

    #[inline(never)]
    fn element_after_children(&mut self, file: usize, tag: &'static str, refused_shown: bool, element: &ElementDecl) {
        if element.read_as_button() && !refused_shown && crate::emit::semantics::unnamed(self.meter, element) {
            let label = format!("give it `{}=\"…\"`, the words a screen reader says", words::LABEL);
            // A component used inside it shows its own words, which are its
            // own instance's: they never name the button.
            let mut used = Vec::new();
            crate::emit::view_uses(self.meter, &element.children, &mut used);
            let (message, ways) = match used.first().and_then(|used| self.components.get(*used)) {
                Some(used) => (
                    format!(
                        "this `{tag}` has no words of its own: what `{}` shows inside it is that component's own, and a screen reader has nothing to say for the `{tag}`",
                        used.syntax.name.text
                    ),
                    vec![label],
                ),
                // A picture beneath it, an `image` or a `symbol`, names it
                // with a `label` of its own.
                None => match picture_tag(self.meter, &element.children) {
                    Some(picture) => (
                        format!("this `{tag}` has no words: nothing shown in it has words, and a screen reader has nothing to say for it"),
                        vec![label, format!("give the `{picture}` beneath it `{}=\"…\"`", words::LABEL)],
                    ),
                    None => (
                        format!("this `{tag}` has no words: nothing shown in it has words, and a screen reader has nothing to say for it"),
                        vec![format!("put a `{}` with its words beneath the `{tag}`", words::TEXT), label],
                    ),
                },
            };
            let fix = Remedy::one_of(Written::ButtonUnnamed, "", &ways, ".");
            self.refuse(file, element.tag.span, ids::BUTTON_UNNAMED, message, fix);
        }
    }

    /// The component `element`, in the view of `component`, names with a
    /// word that is not a tag. A tag from another language is refused as
    /// the table of such forms says ([`crate::foreign::tag`]), and any
    /// other word (`view.unknown_tag`), keeping the `id` it is given
    /// ([`Self::refused_tag_id`]). A `row` of the stack shows a component
    /// alone, so there it offers only the components in reach. Where
    /// `tags`, a line of a view, a lacked name may be a tag a library
    /// brings in, and its `use` line is offered; elsewhere, as beneath a
    /// `for`, only a component's.
    pub(super) fn component_named(&mut self, component: usize, element: &'a syn::Element, row: bool, tags: bool, named: &mut Named<'a>) -> Option<usize> {
        let file = self.site_file(Site::Component(component));
        let tag = element.tag.text.as_str();
        let cx = self.cx(Site::Component(component));
        match self.find(&cx, tag, Space::Value) {
            Found::Item(Item::Component(used)) => {
                self.record_ref(
                    file,
                    element.tag.span,
                    crate::refs::SymbolId::Component(ComponentId(used)),
                    crate::refs::RefKind::Construct,
                    Some(tag),
                );
                return Some(used);
            }
            Found::Item(Item::Broken) => {}
            Found::Nothing if self.refused_may_declare(&cx, tag) => {}
            Found::Nothing if self.foreign(file, tag, || crate::foreign::tag(tag, element.tag.span)) => {}
            // A component of another file that this one does not bring
            // in, as on a route's row.
            // A tag a library brings in is offered only where `tags` says a
            // view's line may be one.
            Found::Nothing if self.word(&cx, tag).is_none() && self.lacked(&cx, tag, Reads::Name(if tags { Takes::Element } else { Takes::Component }), element.tag.span) => {}
            Found::Nothing if row => {
                let at = element.tag.span;
                let message = format!("`{tag}` is not a component");
                // A row takes a component alone: a tag is not offered.
                let pick = self.pick(tag, |visit| self.names_in_reach(&cx, Takes::Component, visit));
                if let Pick::One(name, what) = pick {
                    // The one component it is near, in the edit; the fix
                    // is still the row's own, which names no tag.
                    let message = format!("{message}; `{name}` is {}", self.what_is(what));
                    let write = Some(Edit { at, text: name.to_string() });
                    self.raise(Raised { write, ..Raised::new(file, at, ids::VIEW_UNKNOWN_TAG, message, ROW_FIX) });
                } else {
                    let expected = |_: &Self| Some(Listing { clause: ROW_SHOWS.to_string(), declared: None });
                    self.not_in_set(file, at, at, ids::VIEW_UNKNOWN_TAG, message, pick, ROW_FIX, expected);
                }
            }
            Found::Nothing => {
                let at = element.tag.span;
                let message = format!("`{tag}` is not a tag");
                // A tag or a component in reach: both are taken here. A
                // tag a view is not drawn with is not offered.
                let pick = self.pick(tag, |visit| {
                    for word in self.meter.each(words::offered_tags()) {
                        visit(word, What::Word("a tag"));
                    }
                    self.names_in_reach(&cx, Takes::Component, visit);
                });
                let offered: Vec<&str> = words::offered_tags().collect(); // unmetered: a fixed list of words
                let expected =
                    move |_: &Self| Some(Listing { clause: format!("expected {}, or a component's name", words::either(&offered)), declared: None });
                self.not_in_set(file, at, at, ids::VIEW_UNKNOWN_TAG, message, pick, ids::VIEW_UNKNOWN_TAG.remedy(), expected);
            }
            _ if row => {
                let message = format!("`{tag}` is not a component; {ROW_SHOWS}");
                self.refuse(file, element.tag.span, ids::VIEW_UNKNOWN_TAG, message, ROW_FIX);
            }
            _ => {
                let offered: Vec<&str> = words::offered_tags().collect(); // unmetered: a fixed list of words
                let message = format!("`{tag}` is not a tag: expected {}", words::either(&offered));
                self.refuse(file, element.tag.span, ids::VIEW_UNKNOWN_TAG, message, ids::VIEW_UNKNOWN_TAG.remedy());
            }
        }
        self.refused_tag_id(element, named);
        None
    }

    /// The scheme `color-scheme` fixes, `"light"` or `"dark"`
    /// ([`Checker::attribute_word`]); a value worked out is refused
    /// (`color_scheme.value`).
    fn color_scheme(&mut self, component: usize, file: usize, attribute: &'a syn::Attribute) -> Option<Scheme> {
        self.color_scheme_in(Site::Component(component), file, &attribute.value)
    }

    fn color_scheme_in(&mut self, site: Site, file: usize, value: &'a syn::Expr) -> Option<Scheme> {
        let mut cx = self.cx(site);
        match self.attribute_word(file, Some(&mut cx), words::COLOR_SCHEME_WORDS, value) {
            Ok(words::LIGHT) => Some(Scheme::Light),
            // The other of its two words.
            Ok(_) => Some(Scheme::Dark),
            Err(NoWord::Refused) => None,
            Err(NoWord::WorkedOut) => {
                let message = format!(
                    "`{}` is fixed when the plan is made: it takes {}, written out in quotes",
                    words::COLOR_SCHEME,
                    words::COLOR_SCHEME_WORDS.listed("or")
                );
                self.refuse(file, value.span, ids::COLOR_SCHEME_VALUE, message, ids::COLOR_SCHEME_VALUE.remedy());
                None
            }
        }
    }

    /// Checks a root `status-bar=` or `home-bar=` attribute: either one of its
    /// quoted words (`"auto"`, `"light-content"`, `"dark-content"`, `"hidden"` /
    /// `"auto-hide"`) or a reactive `string` expression.
    fn system_bar_attr(&mut self, component: usize, file: usize, worded: words::Worded, attribute: &'a syn::Attribute) -> Option<Shown> {
        if let syn::ExprKind::Text(_) = &attribute.value.kind {
            let mut cx = self.cx(Site::Component(component));
            match self.attribute_word(file, Some(&mut cx), worded, &attribute.value) {
                Ok(word) => Some(Shown::Fixed(out::Expr {
                    span: attribute.value.span,
                    ty: Ty::Text,
                    kind: out::ExprKind::Text(word.to_owned()),
                })),
                Err(_) => None,
            }
        } else {
            let shown = self.label(component, &attribute.value);
            if let Shown::Fixed(ref expr) = shown
                && let Some(word) = self.fixed_plain_text(expr)
            {
                if !worded.words.contains(&word.as_str()) {
                    let message = format!(
                        "`{}` does not take `\"{word}\"`: write {}",
                        worded.name,
                        worded.listed("or")
                    );
                    self.refuse(file, expr.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                    return None;
                }
                return Some(Shown::Fixed(out::Expr {
                    span: expr.span,
                    ty: Ty::Text,
                    kind: out::ExprKind::Text(word),
                }));
            }
            Some(shown)
        }
    }

    /// Extracts plain static text from a fixed `Text` or interpolation-free `Template` expression.
    fn fixed_plain_text(&self, expr: &out::Expr) -> Option<String> {
        match &expr.kind {
            out::ExprKind::Text(text) => Some(text.clone()),
            out::ExprKind::Template(parts) => {
                let mut joined = String::new();
                for part in self.meter.each(parts) {
                    match part {
                        out::Part::Text(text) => joined.push_str(text),
                        out::Part::Value(_) => return None,
                    }
                }
                Some(joined)
            }
            _ => None,
        }
    }

    /// Checks every top-level `preview` block across all non-test files, once
    /// every component's props and views are checked.
    pub(super) fn previews(&mut self) {
        if self.preview_files.is_empty() {
            return;
        }
        let files = self.preview_files.clone();
        for file in self.meter.each(files) {
            let Some(syntax) = self.files.get(file).map(|info| info.syntax) else { continue };
            for preview in self.meter.each(&syntax.previews) {
                if let Some(decl) = self.check_preview(file, preview) {
                    self.previews.push(decl);
                }
            }
        }
    }

    fn check_preview(&mut self, file: usize, preview: &'a syn::Preview) -> Option<out::PreviewDecl> {
        let element = match preview.nodes.as_slice() {
            [] => return None,
            [syn::Node::Element(element)] => element,
            [only] => {
                let (at, word) = node_word(only);
                let message = format!("a `{}` holds one use of a component, not `{word}`", words::PREVIEW);
                self.refuse(file, at, ids::PREVIEW_BODY, message, ids::PREVIEW_BODY.remedy());
                return None;
            }
            [_, second, ..] => {
                let (at, _) = node_word(second);
                let message = format!(
                    "a `{}` holds one use of a component, and this one holds {} lines",
                    words::PREVIEW,
                    preview.nodes.len()
                );
                self.refuse(file, at, ids::PREVIEW_BODY, message, ids::PREVIEW_BODY.remedy());
                return None;
            }
        };
        let tag = element.tag.text.as_str();
        let at = element.tag.span;
        if words::TAGS.contains(&tag) || words::SVG_PARTS.contains(&tag) { // unmetered: fixed lists of words
            let message = format!("`{tag}` is a tag, not a component: a `{}` holds one use of a component declared in this file", words::PREVIEW);
            self.refuse(file, at, ids::PREVIEW_BODY, message, ids::PREVIEW_BODY.remedy());
            return None;
        }
        let mut cx = self.cx(Site::File(file));
        let used = match self.find(&cx, tag, Space::Value) {
            Found::Item(Item::Component(used)) => {
                if used == self.root {
                    let message = format!("`{tag}` is the root component, which runs the Experience and takes no `{}`", words::PREVIEW);
                    self.refuse(file, at, ids::PREVIEW_ROOT, message, ids::PREVIEW_ROOT.remedy());
                    return None;
                }
                if self.components.get(used).is_some_and(|info| {
                    self.meter.each(&info.host_tags).any(|t| t.library == crate::library::RECORDING && t.tag.text == crate::library::RECORDING_DEVICE)
                }) {
                    let message = format!("`{tag}` is a recording component and takes no `{}`", words::PREVIEW);
                    self.refuse(file, at, ids::RECORDING_USED, message, ids::RECORDING_USED.remedy());
                    return None;
                }
                if let Some(decl_file) = self.components.get(used).map(|info| info.file).filter(|&decl| decl != file) {
                    self.preview_other_file(file, at, tag, used, decl_file);
                    return None;
                }
                self.record_ref(
                    file,
                    at,
                    crate::refs::SymbolId::Component(ComponentId(used)),
                    crate::refs::RefKind::Construct,
                    Some(tag),
                );
                used
            }
            Found::Item(Item::Broken) => return None,
            Found::Nothing if self.refused_may_declare(&cx, tag) => return None,
            Found::Nothing => {
                // If another file declares this component, tell the author to
                // move the preview there rather than suggesting `use`.
                let other = self
                    .meter
                    .each(self.components.iter().enumerate())
                    .find(|(_, info)| info.file != file && !self.files.get(info.file).is_some_and(|f| f.is_library()) && info.syntax.name.text == tag)
                    .map(|(index, info)| (index, info.file));
                if let Some((used, decl_file)) = other {
                    if used == self.root {
                        let message = format!("`{tag}` is the root component, which runs the Experience and takes no `{}`", words::PREVIEW);
                        self.refuse(file, at, ids::PREVIEW_ROOT, message, ids::PREVIEW_ROOT.remedy());
                        return None;
                    }
                    self.preview_other_file(file, at, tag, used, decl_file);
                    return None;
                }
                let message = format!("`{tag}` is not a component declared in this file");
                let pick = self.pick(tag, |visit| {
                    let local_components = self.files.get(file).map(|info| info.components.as_slice()).unwrap_or(&[]);
                    for &id in self.meter.each(local_components) {
                        if id != self.root
                            && let Some(info) = self.components.get(id)
                        {
                            visit(info.syntax.name.text.as_str(), What::Item(Item::Component(id)));
                        }
                    }
                });
                let expected = |_: &Self| Some(Listing { clause: "a preview holds one use of a non-root component declared in this file".to_string(), declared: None });
                self.not_in_set(file, at, at, ids::PREVIEW_BODY, message, pick, ids::PREVIEW_BODY.remedy(), expected);
                return None;
            }
            _ => {
                let message = format!("`{tag}` is not a component: a `{}` holds one use of a component declared in this file", words::PREVIEW);
                self.refuse(file, at, ids::PREVIEW_BODY, message, ids::PREVIEW_BODY.remedy());
                return None;
            }
        };
        if let Some((first_file, first_span)) = self.preview_names.get(&(used, preview.name.text.as_str())).copied() {
            let message = format!("`{tag}` already has a `{}` named \"{}\"", words::PREVIEW, preview.name.text);
            let fix = Remedy::here(Written::PreviewTwice, "Give each preview of a component a name of its own.");
            let mut found = Raised::new(file, preview.name.span, ids::NAME_DECLARED_TWICE, message, fix);
            found.also.push(Seen { file: first_file, at: first_span, note: "the first preview of this name".to_string() });
            self.raise(found);
        } else {
            self.preview_names.insert((used, preview.name.text.as_str()), (file, preview.name.span));
        }
        if let Some(content) = &element.content {
            self.use_content(file, tag, content.span);
        }
        for child in self.meter.each(&element.children) {
            let child_at = match child {
                syn::Node::Element(child) => child.span,
                syn::Node::If { span, .. } | syn::Node::IfCase { span, .. } | syn::Node::For { span, .. } | syn::Node::Match { span, .. } => *span,
            };
            self.use_content(file, tag, child_at);
        }
        for part in self.meter.each(&element.parts) {
            let mark = if part.doubled { words::PART_MARK } else { words::COLON };
            let message = format!("`{mark}{}` is not allowed on a use inside a `{}`", part.name.text, words::PREVIEW);
            let fix = Remedy::written(
                Written::PreviewPart,
                format!("Remove the `{mark}{}` block from this `{}`.", part.name.text, words::PREVIEW),
            );
            self.refuse(file, part.name.span, ids::PREVIEW_ATTRIBUTE, message, fix);
        }
        if let Some(args) = &element.arguments {
            self.refuse_spread_arguments(file, args, &format!("component `{tag}`"));
        }
        let incomplete = self.incomplete_component(used);
        let written = element
            .arguments
            .iter() // unmetered: walked through `each` below
            .flatten()
            .filter(|argument| argument.spread.is_none())
            .map(|argument| (argument.name.as_ref(), &argument.value, argument.span))
            .chain(element.attributes.iter().map(|attribute| (Some(&attribute.name), &attribute.value, attribute.span))); // unmetered: walked through `each` below
        let mut props = Vec::new();
        let mut scheme = None;
        let mut seen_scheme = false;
        for (written_name, value, span) in self.meter.each(written) {
            let Some(attribute) = written_name.filter(|attribute| {
                let text = attribute.text.as_str();
                let is_prop = matches!(self.components.get(used).and_then(|info| info.members.get(text)), Some(Member::Prop(_)));
                !is_prop
                    && (text == words::COLOR_SCHEME
                        || text == words::ID
                        || words::USE_PLACEMENT.contains(&text)
                        || words::attribute_word(text)
                        || super::router::ROW_WORDS.contains(&text)) // unmetered: fixed lists of words
            }) else {
                props.push((written_name, value, span));
                continue;
            };
            let text = attribute.text.as_str();
            if text == words::COLOR_SCHEME {
                if seen_scheme {
                    let message = format!("`{text}` is given twice on this `{}` of `{tag}`", words::PREVIEW);
                    self.refuse(file, attribute.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                } else {
                    seen_scheme = true;
                    scheme = self.color_scheme_in(Site::File(file), file, value);
                }
            } else if !incomplete {
                let message = format!(
                    "`{text}` is not allowed in a `{}`: a `{}` takes the props of `{tag}` and an optional `{}`",
                    words::PREVIEW,
                    words::PREVIEW,
                    words::COLOR_SCHEME
                );
                self.refuse(file, attribute.span, ids::PREVIEW_ATTRIBUTE, message, ids::PREVIEW_ATTRIBUTE.remedy());
            }
        }
        let filled = self.fill_props_indexed(&mut cx, used, props, Filler::Preview { name: at })?;
        let mut prop_decls = Vec::new();
        for (prop, fill) in self.meter.each(filled) {
            if let out::Fill::Value(value) = fill {
                prop_decls.push(out::PreviewPropDecl { prop, value });
            }
        }
        self.meter.charge(preview.name.text.len());
        Some(out::PreviewDecl {
            file: out::FileId(file),
            span: preview.span,
            name: preview.name.clone(),
            use_span: element.span,
            component: ComponentId(used),
            scheme,
            props: prop_decls,
        })
    }

    fn preview_other_file(&mut self, file: usize, at: Span, tag: &str, used: usize, decl_file: usize) {
        let decl_path = self.files.get(decl_file).map_or("", |info| info.path);
        let this_path = self.files.get(file).map_or("", |info| info.path);
        let decl_shown = format!("{decl_path}{}", words::SOURCE_EXTENSION);
        let this_shown = format!("{this_path}{}", words::SOURCE_EXTENSION);
        self.meter.charge(decl_shown.len().saturating_add(this_shown.len()));
        let message = format!(
            "`{tag}` is declared in `{decl_shown}`, not in `{this_shown}`: a `{}` belongs in the file that declares its component",
            words::PREVIEW
        );
        let fix = Remedy::written(Written::PreviewOtherFile, format!("Move this `{}` to `{decl_shown}`.", words::PREVIEW));
        let mut found = Raised::new(file, at, ids::PREVIEW_OTHER_FILE, message, fix);
        if let Some(decl_span) = self.components.get(used).map(|info| info.syntax.name.span) {
            found.also.push(Seen { file: decl_file, at: decl_span, note: format!("`{tag}` is declared here") });
        }
        self.raise(found);
    }

    /// Resolves an `image` element's source: an explicit empty placeholder
    /// (`image ""`), a quoted file path, a single publish-time media picture,
    /// or a multi-choice publish-time media expression (`CheckedPicture::Choices`).
    fn image_picture(&mut self, component: usize, file: usize, written: &'a syn::Expr) -> Option<CheckedPicture> {
        if let syn::ExprKind::Text(path) = &written.kind {
            if path.is_empty() {
                return Some(CheckedPicture::Placeholder);
            }
            return self.picture(component, file, written, false).map(CheckedPicture::One);
        }
        if !matches!(&written.kind, syn::ExprKind::Template(_)) {
            let before = self.refusals.len();
            let mut cx = self.cx(Site::Component(component));
            let mut checked = self.expr(&mut cx, written, None);
            if self.refusals.len() == before {
                self.canonicalize_pkg_asset_expr(file, &mut checked);
                if self.is_media_picture_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("still");
                    let message = format!(
                        "`{}` takes a file's path in quotes or a text value that holds an address. `{label}` is a `Picture`: write `{} {label}.address`.",
                        words::IMAGE,
                        words::IMAGE
                    );
                    self.refuse(file, written.span, ids::IMAGE_SOURCE, message, ids::IMAGE_SOURCE.remedy());
                    return None;
                }
                if self.is_media_audio_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("clip");
                    let message = format!("`{label}` is an `Audio`, and an `{}` shows a picture", words::IMAGE);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if let Some(candidates) = self.resolve_media_images(component, &checked) {
                    self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Image);
                    let mut resolved: Vec<(String, u32, u32)> = Vec::new();
                    for candidate in self.meter.each(candidates) {
                        let one = match candidate {
                            super::media::ResolvedPictureCandidate::MediaStep(step_idx) => {
                                let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                    return None;
                                };
                                if step.chosen.is_some() {
                                    self.check_picture_limits(file, written.span, &step.address, step.width, step.height, step.bytes)?
                                } else {
                                    (step.address, step.width, step.height)
                                }
                            }
                            super::media::ResolvedPictureCandidate::VideoPosterStep(step_idx) => {
                                let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                    return None;
                                };
                                let poster_path = step.poster?;
                                if step.chosen.is_some() && step.poster_bytes > 0 {
                                    self.check_picture_limits(
                                        file,
                                        written.span,
                                        &poster_path,
                                        step.poster_width,
                                        step.poster_height,
                                        step.poster_bytes,
                                    )?
                                } else {
                                    (poster_path, step.poster_width, step.poster_height)
                                }
                            }
                            super::media::ResolvedPictureCandidate::FolderAsset { path, width, height, bytes } => {
                                self.check_picture_limits(file, written.span, &path, width, height, bytes)?
                            }
                        };
                        resolved.push(one);
                    }
                    return match resolved.len() {
                        0 => None,
                        1 => resolved.pop().map(CheckedPicture::One),
                        _ => {
                            let checked = self.wrap_pkg_asset_remaps(file, checked, &resolved, |item| item.0.as_str());
                            Some(CheckedPicture::Choices(checked, resolved))
                        }
                    };
                }
                if let Some(audio_path) = self.audio_candidate_in_expr(component, &checked) {
                    let message = format!("`{audio_path}` is an audio clip, and an `{}` shows a picture", words::IMAGE);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if checked.ty == Ty::Text {
                    if !self.runtime_media_limits_checked && !self.media_steps.is_empty() {
                        self.runtime_media_limits_checked = true;
                        for step_idx in 0..self.media_steps.len() {
                            if !self.meter.charge(1) {
                                return None;
                            }
                            let Some((address, width, height, bytes)) = self.media_steps.get(step_idx).and_then(|step| {
                                if step.chosen.is_none() {
                                    return None;
                                }
                                match step.kind {
                                    crate::media::MediaKind::Picture => {
                                        Some((step.address.clone(), step.width, step.height, step.bytes))
                                    }
                                    crate::media::MediaKind::Video => (step.poster_bytes > 0)
                                        .then(|| step.poster.clone())
                                        .flatten()
                                        .map(|poster| (poster, step.poster_width, step.poster_height, step.poster_bytes)),
                                    crate::media::MediaKind::Model3d | crate::media::MediaKind::Audio => None,
                                }
                            }) else {
                                continue;
                            };
                            self.check_picture_limits(file, written.span, &address, width, height, bytes)?;
                        }
                    }
                    let runtime_paths = self.collect_runtime_image_folder_pictures(component, file, written.span, &checked)?;
                    self.collect_runtime_video_poster_steps(component, &checked);
                    let checked = self.wrap_pkg_asset_remaps(file, checked, &runtime_paths, String::as_str);
                    return Some(CheckedPicture::Runtime(checked));
                }
            } else {
                self.refusals.truncate(before);
            }
        }
        let what = match &written.kind {
            syn::ExprKind::Template(_) => "a template, worked out as the view runs",
            _ => "a value",
        };
        let message = format!("an `{}` names its file in quoted text, and this is {what}", words::IMAGE);
        self.refuse(file, written.span, ids::IMAGE_SOURCE, message, ids::IMAGE_SOURCE.remedy());
        None
    }

    /// The picture an `image` or a `video`'s `poster=` shows, by `written`:
    /// quoted text, never a value or a template (`image.source` or
    /// `video.poster`); the path of a file of the folder handed in
    /// (`asset.missing`, with the edit to the one path near it, when there is
    /// one); a picture the phone reads (`asset.kind`); and within what the
    /// phone takes, of the file and of every file the views show together,
    /// each counted once in the order the views are checked
    /// (`asset.too_large`). Gives its path and its size in pixels.
    pub(super) fn picture(&mut self, _component: usize, file: usize, written: &'a syn::Expr, poster: bool) -> Option<(String, u32, u32)> {
        let syn::ExprKind::Text(path) = &written.kind else {
            let what = match &written.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            if poster {
                let message = format!("`{}` names a picture file in quoted text, and this is {what}", words::POSTER);
                self.refuse(file, written.span, ids::VIDEO_POSTER, message, ids::VIDEO_POSTER.remedy());
            } else {
                let message = format!("an `{}` names its file in quoted text, and this is {what}", words::IMAGE);
                self.refuse(file, written.span, ids::IMAGE_SOURCE, message, ids::IMAGE_SOURCE.remedy());
            }
            return None;
        };
        let row = self.asset_row(file, written.span, path)?;
        let crate::AssetKind::Picture { width, height } = row.kind else {
            let shown = if poster { format!("`{}`", words::POSTER) } else { format!("an `{}`", words::IMAGE) };
            let message = match row.kind {
                crate::AssetKind::Font => format!("`{path}` is a font, and {shown} shows a picture"),
                crate::AssetKind::Video { .. } => format!("`{path}` is a video, and {shown} shows a picture"),
                crate::AssetKind::Audio => format!("`{path}` is an audio file, and {shown} shows a picture"),
                _ => format!("`{path}` is no PNG, JPEG or WebP file whose size the phone reads"),
            };
            self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
            return None;
        };
        self.check_picture_limits(file, written.span, row.path, width, height, row.bytes)
    }

    pub(super) fn check_picture_limits(&mut self, file: usize, at: Span, path: &str, width: u32, height: u32, bytes: u64) -> Option<(String, u32, u32)> {
        let counted = self.shown_paths.contains(path);
        let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(bytes) };
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        let over = if bytes > MAX_ASSET_BYTES {
            Some(format!("`{path}` holds {bytes} bytes, and a file is at most {MAX_ASSET_MB} MB"))
        } else if width > MAX_PICTURE_SIDE || height > MAX_PICTURE_SIDE {
            Some(format!("`{path}` is {width} by {height} pixels, and a picture is at most {MAX_PICTURE_SIDE} pixels on a side"))
        } else if pixels > MAX_PICTURE_PIXELS {
            Some(format!("`{path}` is {width} by {height} pixels, {pixels} in all, and the phone reads a picture of at most {MAX_PICTURE_PIXELS} pixels"))
        } else if together > MAX_ASSETS_BYTES {
            Some(format!("with `{path}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB"))
        } else {
            None
        };
        if let Some(message) = over {
            self.refuse(file, at, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
            return None;
        }
        if !counted {
            self.shown_paths.insert(path.to_owned());
            self.shown_bytes = together;
        }
        Some((path.to_owned(), width, height))
    }

    /// Resolves a `video` element's source with 4-form parity with `image`:
    /// (1) quoted folder path, (2) single publish-time generated `Video.address`,
    /// (3) multi-choice publish-time finite-domain expression, or (4) runtime
    /// `string` expression. Refuses direct `Video` / `Picture` records, templates,
    /// and non-string expressions (`video.source`).
    fn video_source(&mut self, component: usize, file: usize, written: &'a syn::Expr) -> Option<VideoSource> {
        if let syn::ExprKind::Text(path) = &written.kind {
            if path.is_empty() {
                return Some(VideoSource::Empty);
            }
            let (path, width, height) = self.video_file(file, written)?;
            return Some(VideoSource::One(VideoAsset { path, width, height }));
        }
        if !matches!(&written.kind, syn::ExprKind::Template(_)) {
            let before = self.refusals.len();
            let mut cx = self.cx(Site::Component(component));
            let mut checked = self.expr(&mut cx, written, None);
            if self.refusals.len() == before {
                self.canonicalize_pkg_asset_expr(file, &mut checked);
                if self.is_media_video_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("intro");
                    let message = format!(
                        "`{}` takes a file's path in quotes or a text value that holds an address. `{label}` is a `Video`: write `{} {label}.address`.",
                        words::VIDEO,
                        words::VIDEO
                    );
                    self.refuse(file, written.span, ids::VIDEO_SOURCE, message, ids::VIDEO_SOURCE.remedy());
                    return None;
                }
                if self.is_media_picture_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("still");
                    let message = format!("`{label}` is a `Picture`, and a `{}` plays a video", words::VIDEO);
                    self.refuse(file, written.span, ids::VIDEO_SOURCE, message, ids::VIDEO_SOURCE.remedy());
                    return None;
                }
                if self.is_media_audio_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("clip");
                    let message = format!("`{label}` is an `Audio`, and a `{}` plays a video", words::VIDEO);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if let Some(candidates) = self.resolve_media_videos(component, &checked) {
                    self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Video);
                    let mut resolved: Vec<VideoAsset> = Vec::new();
                    for candidate in self.meter.each(candidates) {
                        let (path, width, height) = match candidate {
                            super::media::ResolvedVideoCandidate::MediaStep(step_idx) => {
                                let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                    return None;
                                };
                                if step.chosen.is_some() {
                                    self.check_video_limits(file, written.span, &step.address, step.width, step.height, step.bytes)?
                                } else {
                                    (step.address, step.width, step.height)
                                }
                            }
                            super::media::ResolvedVideoCandidate::FolderAsset { path, width, height, bytes } => {
                                self.check_video_limits(file, written.span, &path, width, height, bytes)?
                            }
                        };
                        resolved.push(VideoAsset { path, width, height });
                    }
                    return match resolved.len() {
                        0 => None,
                        1 => resolved.pop().map(VideoSource::One),
                        _ => {
                            let checked = self.wrap_pkg_asset_remaps(file, checked, &resolved, |item| item.path.as_str());
                            Some(VideoSource::Choices(checked, resolved))
                        }
                    };
                }
                if let Some(audio_path) = self.audio_candidate_in_expr(component, &checked) {
                    let message = format!("`{audio_path}` is an audio clip, and a `{}` plays a video", words::VIDEO);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if checked.ty == Ty::Text {
                    if !self.runtime_video_media_limits_checked && !self.media_steps.is_empty() {
                        self.runtime_video_media_limits_checked = true;
                        for step_idx in 0..self.media_steps.len() {
                            if !self.meter.charge(1) {
                                return None;
                            }
                            let Some((address, width, height, bytes)) = self.media_steps.get(step_idx).and_then(|step| {
                                (step.kind == crate::media::MediaKind::Video && step.chosen.is_some())
                                    .then(|| (step.address.clone(), step.width, step.height, step.bytes))
                            }) else {
                                continue;
                            };
                            self.check_video_limits(file, written.span, &address, width, height, bytes)?;
                        }
                    }
                    let runtime_paths = self.collect_runtime_video_folder_assets(component, file, written.span, &checked)?;
                    let checked = self.wrap_pkg_asset_remaps(file, checked, &runtime_paths, String::as_str);
                    return Some(VideoSource::Runtime(checked));
                }
            } else {
                self.refusals.truncate(before);
            }
        }
        let what = match &written.kind {
            syn::ExprKind::Template(_) => "a template, worked out as the view runs",
            _ => "a value",
        };
        let message = format!("a `{}` names its file in quoted text or a `string` address, and this is {what}", words::VIDEO);
        self.refuse(file, written.span, ids::VIDEO_SOURCE, message, ids::VIDEO_SOURCE.remedy());
        None
    }

    /// Resolves a `video`'s `poster=<expr>` with 4-form parity with `image`:
    /// (1) quoted folder path, (2) single publish-time generated address
    /// (`intro.poster` or `still.address`), (3) multi-choice publish-time
    /// finite-domain expression, or (4) runtime `string` expression.
    fn video_poster(&mut self, component: usize, file: usize, written: &'a syn::Expr) -> Option<VideoPoster> {
        if matches!(&written.kind, syn::ExprKind::Text(_)) {
            let (path, width, height) = self.picture(component, file, written, true)?;
            return Some(VideoPoster::One(Picture { path, width, height, fit: ImageFit::default() }));
        }
        if !matches!(&written.kind, syn::ExprKind::Template(_)) {
            let before = self.refusals.len();
            let mut cx = self.cx(Site::Component(component));
            let mut checked = self.expr(&mut cx, written, None);
            if self.refusals.len() == before {
                self.canonicalize_pkg_asset_expr(file, &mut checked);
                if self.is_media_video_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("intro");
                    let message = format!(
                        "`{}` takes a picture path in quotes or a text value that holds an address. `{label}` is a `Video`: write `{}={label}.poster`.",
                        words::POSTER,
                        words::POSTER
                    );
                    self.refuse(file, written.span, ids::VIDEO_POSTER, message, ids::VIDEO_POSTER.remedy());
                    return None;
                }
                if self.is_media_picture_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("still");
                    let message = format!(
                        "`{}` takes a picture path in quotes or a text value that holds an address. `{label}` is a `Picture`: write `{}={label}.address`.",
                        words::POSTER,
                        words::POSTER
                    );
                    self.refuse(file, written.span, ids::VIDEO_POSTER, message, ids::VIDEO_POSTER.remedy());
                    return None;
                }
                if self.is_media_audio_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("clip");
                    let message = format!("`{label}` is an `Audio`, and `{}` shows a picture", words::POSTER);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if let Some(candidates) = self.resolve_media_images(component, &checked) {
                    self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Image);
                    let mut resolved: Vec<Picture> = Vec::new();
                    for candidate in self.meter.each(candidates) {
                        let (path, width, height) = match candidate {
                            super::media::ResolvedPictureCandidate::MediaStep(step_idx) => {
                                let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                    return None;
                                };
                                if step.chosen.is_some() {
                                    self.check_picture_limits(file, written.span, &step.address, step.width, step.height, step.bytes)?
                                } else {
                                    (step.address, step.width, step.height)
                                }
                            }
                            super::media::ResolvedPictureCandidate::VideoPosterStep(step_idx) => {
                                let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                    return None;
                                };
                                let poster_path = step.poster?;
                                if step.chosen.is_some() && step.poster_bytes > 0 {
                                    self.check_picture_limits(
                                        file,
                                        written.span,
                                        &poster_path,
                                        step.poster_width,
                                        step.poster_height,
                                        step.poster_bytes,
                                    )?
                                } else {
                                    (poster_path, step.poster_width, step.poster_height)
                                }
                            }
                            super::media::ResolvedPictureCandidate::FolderAsset { path, width, height, bytes } => {
                                self.check_picture_limits(file, written.span, &path, width, height, bytes)?
                            }
                        };
                        resolved.push(Picture { path, width, height, fit: ImageFit::default() });
                    }
                    return match resolved.len() {
                        0 => None,
                        1 => resolved.pop().map(VideoPoster::One),
                        _ => {
                            let checked = self.wrap_pkg_asset_remaps(file, checked, &resolved, |item| item.path.as_str());
                            Some(VideoPoster::Choices(checked, resolved))
                        }
                    };
                }
                if let Some(audio_path) = self.audio_candidate_in_expr(component, &checked) {
                    let message = format!("`{audio_path}` is an audio clip, and `{}` shows a picture", words::POSTER);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if checked.ty == Ty::Text {
                    if !self.runtime_media_limits_checked && !self.media_steps.is_empty() {
                        self.runtime_media_limits_checked = true;
                        for step_idx in 0..self.media_steps.len() {
                            if !self.meter.charge(1) {
                                return None;
                            }
                            let Some((address, width, height, bytes)) = self.media_steps.get(step_idx).and_then(|step| {
                                if step.chosen.is_none() {
                                    return None;
                                }
                                match step.kind {
                                    crate::media::MediaKind::Picture => {
                                        Some((step.address.clone(), step.width, step.height, step.bytes))
                                    }
                                    crate::media::MediaKind::Video => (step.poster_bytes > 0)
                                        .then(|| step.poster.clone())
                                        .flatten()
                                        .map(|poster| (poster, step.poster_width, step.poster_height, step.poster_bytes)),
                                    crate::media::MediaKind::Model3d | crate::media::MediaKind::Audio => None,
                                }
                            }) else {
                                continue;
                            };
                            self.check_picture_limits(file, written.span, &address, width, height, bytes)?;
                        }
                    }
                    let runtime_paths = self.collect_runtime_image_folder_pictures(component, file, written.span, &checked)?;
                    self.collect_runtime_video_poster_steps(component, &checked);
                    let checked = self.wrap_pkg_asset_remaps(file, checked, &runtime_paths, String::as_str);
                    return Some(VideoPoster::Runtime(checked));
                }
            } else {
                self.refusals.truncate(before);
            }
        }
        let what = match &written.kind {
            syn::ExprKind::Template(_) => "a template, worked out as the view runs",
            _ => "a value",
        };
        let message = format!("`{}` names a picture file in quoted text or a `string` address, and this is {what}", words::POSTER);
        self.refuse(file, written.span, ids::VIDEO_POSTER, message, ids::VIDEO_POSTER.remedy());
        None
    }

    /// The video a `video` plays, by `written`, its content: quoted text,
    /// never a value or a template (`video.source`); the path of a file of
    /// the folder handed in (`asset.missing`); a video file whose size the
    /// phone reads (`asset.kind`); and within what the phone takes
    /// (`asset.too_large`). Gives its path and its size in pixels.
    fn video_file(&mut self, file: usize, written: &'a syn::Expr) -> Option<(String, u32, u32)> {
        let syn::ExprKind::Text(path) = &written.kind else {
            let what = match &written.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!("a `{}` names its file in quoted text, and this is {what}", words::VIDEO);
            self.refuse(file, written.span, ids::VIDEO_SOURCE, message, ids::VIDEO_SOURCE.remedy());
            return None;
        };
        let row = self.asset_row(file, written.span, path)?;
        let crate::AssetKind::Video { width, height } = row.kind else {
            let message = match row.kind {
                crate::AssetKind::Picture { .. } => format!("`{path}` is a picture, and a `{}` plays a video", words::VIDEO),
                crate::AssetKind::Font => format!("`{path}` is a font, and a `{}` plays a video", words::VIDEO),
                crate::AssetKind::Audio => format!("`{path}` is an audio file, and a `{}` plays a video", words::VIDEO),
                _ => format!("`{path}` is no MP4, MOV or WebM file whose size the phone reads"),
            };
            self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
            return None;
        };
        self.check_video_limits(file, written.span, row.path, width, height, row.bytes)
    }

    pub(super) fn check_video_limits(&mut self, file: usize, at: Span, path: &str, width: u32, height: u32, bytes: u64) -> Option<(String, u32, u32)> {
        let counted = self.shown_paths.contains(path);
        let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(bytes) };
        let over = if bytes > MAX_ASSET_BYTES {
            Some(format!("`{path}` holds {bytes} bytes, and a file is at most {MAX_ASSET_MB} MB"))
        } else if together > MAX_ASSETS_BYTES {
            Some(format!("with `{path}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB"))
        } else {
            None
        };
        if let Some(message) = over {
            self.refuse(file, at, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
            return None;
        }
        if !counted {
            self.shown_paths.insert(path.to_owned());
            self.shown_bytes = together;
        }
        Some((path.to_owned(), width, height))
    }

    /// A fixed boolean flag on a `video` (`autoplay`). Only literal `true` or
    /// `false` is accepted (`video.flag`).
    fn video_flag(&mut self, file: usize, name: &str, value: &'a syn::Expr) -> Option<bool> {
        match &value.kind {
            syn::ExprKind::Boolean(flag) => Some(*flag),
            _ => {
                let message = format!("`{name}` is fixed when the plan is made: it takes `{}` or `{}`", words::TRUE, words::FALSE);
                self.refuse(file, value.span, ids::VIDEO_FLAG, message, ids::VIDEO_FLAG.remedy());
                None
            }
        }
    }

    /// A reactive boolean attribute on a `video`: `paused`, `muted` or `loop`.
    fn video_bool(&mut self, component: usize, file: usize, name: &str, value: &'a syn::Expr) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Boolean)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Boolean {
            let message = format!("`{name}=` takes a `{}`, and this is a `{}`", words::BOOLEAN, self.show(&expr.ty));
            self.refuse(file, value.span, ids::VIDEO_VALUE, message, ids::VIDEO_VALUE.remedy());
            return None;
        }
        Some(if matches!(expr.kind, out::ExprKind::Boolean(_)) { Shown::Fixed(expr) } else { Shown::Bound(expr) })
    }

    /// A reactive numeric attribute on a `video`: `volume` (`0..=1`),
    /// `playback-rate` (`0.25..=4.0`), or `current-time` (`>= 0`). Refuses
    /// literals outside `[min, max]` at compile time; runtime values clamp.
    fn video_number(
        &mut self,
        component: usize,
        file: usize,
        name: &str,
        value: &'a syn::Expr,
        min: Option<f64>,
        max: Option<f64>,
    ) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Number)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Number {
            let message = format!("`{name}=` takes a `{}`, and this is a `{}`", words::NUMBER, self.show(&expr.ty));
            self.refuse(file, value.span, ids::VIDEO_VALUE, message, ids::VIDEO_VALUE.remedy());
            return None;
        }
        if let Some(n) = const_number(&expr) {
            let out_of_range = !n.is_finite()
                || min.is_some_and(|lo| n < lo)
                || max.is_some_and(|hi| n > hi);
            if out_of_range {
                let bounds = match (min, max) {
                    (Some(lo), Some(hi)) => format!("from `{lo}` to `{hi}`"),
                    (Some(lo), None) => format!("at least `{lo}`"),
                    (None, Some(hi)) => format!("at most `{hi}`"),
                    (None, None) => "finite".to_string(),
                };
                let message = format!("`{name}=` takes a number {bounds}, and `{n}` is outside that range");
                self.refuse(file, value.span, ids::VIDEO_VALUE, message, ids::VIDEO_VALUE.remedy());
                return None;
            }
        }
        Some(if const_number(&expr).is_some() { Shown::Fixed(expr) } else { Shown::Bound(expr) })
    }

    /// Fixed `audio=` policy on a `video`: `"ambient"`, `"duck"` or `"exclusive"`.
    fn video_audio(&mut self, file: usize, value: &'a syn::Expr) -> Option<VideoAudioPolicy> {
        if let syn::ExprKind::Text(word) = &value.kind {
            match word.as_str() {
                "ambient" => return Some(VideoAudioPolicy::Ambient),
                "duck" => return Some(VideoAudioPolicy::Duck),
                "exclusive" => return Some(VideoAudioPolicy::Exclusive),
                _ => {}
            }
        }
        let message = format!("`{}=` takes `\"ambient\"`, `\"duck\"` or `\"exclusive\"` in quotes", words::AUDIO);
        self.refuse(file, value.span, ids::VIDEO_AUDIO, message, ids::VIDEO_AUDIO.remedy());
        None
    }

    /// Reads and checks the `.luau` drawing script a `canvas` names after its
    /// tag: quoted text (`canvas.source`), present among `.luau` files handed
    /// in (`asset.missing` / `asset.kind`), within byte limits
    /// (`asset.too_large`), a valid `Node<Inputs>` drawing script whose
    /// `context:shader(...)` calls use plain literal paths to existing `.wgsl`
    /// shaders.
    fn canvas_script(&mut self, file: usize, written: &'a syn::Expr) -> Option<CanvasLoaded> {
        let syn::ExprKind::Text(path) = &written.kind else {
            let what = match &written.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!("a `{}` names its script in quoted text, and this is {what}", crate::library::CANVAS);
            self.refuse(file, written.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            return None;
        };
        let Some(&script_file) = self.script_files.get(path.as_str()) else {
            // If a non-script asset exists at this path, refuse by kind.
            let rows = self.assets;
            self.meter.charge(path.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
            let found = rows.partition_point(|row| row.path < path.as_str());
            if rows.get(found).is_some_and(|row| row.path == path.as_str()) {
                let message = format!("`{path}` is not a `.luau` drawing script");
                self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                return None;
            }
            let said = format!("no `.luau` script file in the folder is `{path}`");
            let pick = self.pick(path, |visit| {
                for info in &self.files { // unmetered: each charged by the visit
                    if info.script {
                        visit(info.path, What::Word("a `.luau` script in the folder"));
                    }
                }
            });
            let fix = ids::ASSET_MISSING.remedy();
            match pick {
                Pick::One(name, _) => {
                    let write = words::quoted(name).map(|text| Edit { at: written.span, text });
                    let message = format!("{said}; `{name}` is a script in the folder");
                    self.raise(Raised { write, ..Raised::new(file, written.span, ids::ASSET_MISSING, message, fix) });
                }
                Pick::Many(one, two, count) => {
                    let message = match count.saturating_sub(2) {
                        0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                    };
                    self.refuse(file, written.span, ids::ASSET_MISSING, message, fix);
                }
                Pick::Nothing => self.refuse(file, written.span, ids::ASSET_MISSING, said, fix),
            }
            return None;
        };
        let Some(info) = self.files.get(script_file) else { return None };
        if info.unread {
            return None;
        }
        let script_bytes = u64::try_from(info.text.len()).unwrap_or(u64::MAX);
        let counted = self.shown_paths.contains(path.as_str());
        let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(script_bytes) };
        let over = if script_bytes > MAX_ASSET_BYTES {
            Some(format!("`{path}` holds {script_bytes} bytes, and a file is at most {MAX_ASSET_MB} MB"))
        } else if together > MAX_ASSETS_BYTES {
            Some(format!("with `{path}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB"))
        } else {
            None
        };
        if let Some(message) = over {
            self.refuse(file, written.span, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
            return None;
        }
        if !counted {
            self.shown_paths.insert(path.clone());
            self.shown_bytes = together;
        }
        let cached = self.analyze_script(script_file)?;
        Some(CanvasLoaded {
            script: path.clone(),
            analysis: Rc::clone(&cached.analysis),
            audio_processors: Arc::clone(&cached.audio_processors),
        })
    }

    /// Analyzes a `.luau` script file once, reporting its script-level problems
    /// and checking every literal `context:shader("...")` and
    /// `Audio.start("...")` file reference on the script's own lines. Shares
    /// the result via `Rc` across all referencing canvases.
    fn analyze_script(&mut self, script_file: usize) -> Option<Rc<CachedCanvasScript>> {
        if let Some(cached) = self.analyzed_scripts.get(&script_file) {
            return cached.as_ref().map(Rc::clone);
        }
        let text = self.files.get(script_file).map(|info| info.text)?;
        let analysis = crate::luau::read(text, self.meter);
        if self.meter.out() {
            return None;
        }
        for problem in self.meter.each(&analysis.problems) {
            match problem {
                crate::luau::ScriptProblem::NotNode { span, detail }
                | crate::luau::ScriptProblem::BadInputsAlias { span, detail } => {
                    self.refuse(script_file, *span, ids::CANVAS_SCRIPT_KIND, detail.clone(), ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::luau::ScriptProblem::UnsupportedInput { span, name, found } => {
                    let message = match found.as_str() {
                        "Artboard" => format!(
                            "input `{name}` uses `Input<Artboard>`; in Nux this kind is named `Input<Component>` (supported: `number`, `boolean`, `string`, `Color`, `Trigger`, `Image`, `Video`, and `Component`)"
                        ),
                        _ => format!(
                            "input `{name}` uses `Input<{found}>`, and a `canvas` supports `number`, `boolean`, `string`, `Color`, `Trigger`, `Image`, `Video`, and `Component`"
                        ),
                    };
                    self.refuse(script_file, *span, ids::CANVAS_SCRIPT_KIND, message, ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::luau::ScriptProblem::UnsupportedEvent { span, name, found } => {
                    let message = format!(
                        "event `{name}` uses `{found}`, and a `canvas` supports `Event`, `Event<number>`, `Event<boolean>`, and `Event<string>`"
                    );
                    self.refuse(script_file, *span, ids::CANVAS_SCRIPT_KIND, message, ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::luau::ScriptProblem::DuplicateInput { span, name, first } => {
                    let message = format!("input `{name}` is declared twice in this script");
                    let mut raised = Raised::new(script_file, *span, ids::CANVAS_INPUT_NAME, message, ids::CANVAS_INPUT_NAME.remedy());
                    raised.also.push(Seen { file: script_file, at: *first, note: format!("first declared `{name}` here") });
                    self.raise(raised);
                }
                crate::luau::ScriptProblem::ReservedInput { span, name } => {
                    let message = format!("input `{name}` shares a name with one of `canvas`'s own attributes");
                    self.refuse(script_file, *span, ids::CANVAS_INPUT_NAME, message, ids::CANVAS_INPUT_NAME.remedy());
                }
                crate::luau::ScriptProblem::ComputedShader { span } => {
                    let message = "this `context:shader(...)` call does not pass a plain quoted shader path".to_owned();
                    self.refuse(script_file, *span, ids::CANVAS_SHADER_PATH, message, ids::CANVAS_SHADER_PATH.remedy());
                }
                crate::luau::ScriptProblem::ComputedAudioProcessor { span } => {
                    let message = "this `Audio.start(...)` call does not pass a plain quoted `.luau` audio processor path".to_owned();
                    self.refuse(script_file, *span, ids::CANVAS_SHADER_PATH, message, ids::CANVAS_SHADER_PATH.remedy());
                }
                crate::luau::ScriptProblem::ComputedEmit { span } => {
                    let message = "this `context:emit(...)` call does not pass a plain quoted event name".to_owned();
                    self.refuse(script_file, *span, ids::CANVAS_INPUT_NAME, message, ids::CANVAS_INPUT_NAME.remedy());
                }
            }
        }
        if analysis.inputs_known {
            for emit_call in self.meter.each(&analysis.emits) {
                if analysis.event_by_name(&emit_call.event).is_none() {
                    let pick = self.pick(&emit_call.event, |visit| {
                        for ev in &analysis.events { // unmetered: each charged by the visit
                            visit(ev.name.as_str(), What::Word("an event in `Events`"));
                        }
                    });
                    let message = match pick {
                        Pick::One(suggested, _) => format!(
                            "`context:emit(\"{}\", ...)` names no declared event; `Events` declares `{suggested}`",
                            emit_call.event
                        ),
                        _ if analysis.events.is_empty() => format!(
                            "`context:emit(\"{}\", ...)` names an undeclared event, and this script declares no `Events`",
                            emit_call.event
                        ),
                        _ => format!(
                            "`context:emit(\"{}\", ...)` names no event declared in this script's `Events`",
                            emit_call.event
                        ),
                    };
                    self.refuse(script_file, emit_call.span, ids::CANVAS_UNKNOWN_INPUT, message, ids::CANVAS_UNKNOWN_INPUT.remedy());
                }
            }
        }
        for call in self.meter.each(&analysis.shaders) {
            let (canonical_path, shader_bytes) = if let Some(&shader_file) = self.shader_files.get(call.path.as_str()) {
                let Some(info) = self.files.get(shader_file) else { continue };
                if info.unread {
                    continue;
                }
                (call.path.clone(), u64::try_from(info.text.len()).unwrap_or(u64::MAX))
            } else {
                let Some(row) = self.asset_row(script_file, call.span, &call.path) else { continue };
                if row.kind != crate::AssetKind::Shader {
                    let message = match row.kind {
                        crate::AssetKind::Picture { .. } => format!("`{}` is a picture, and `context:shader` takes a `.wgsl` shader", call.path),
                        crate::AssetKind::Font => format!("`{}` is a font, and `context:shader` takes a `.wgsl` shader", call.path),
                        crate::AssetKind::Video { .. } => format!("`{}` is a video, and `context:shader` takes a `.wgsl` shader", call.path),
                        crate::AssetKind::Model3d => format!("`{}` is a 3D model, and `context:shader` takes a `.wgsl` shader", call.path),
                        crate::AssetKind::Audio => format!("`{}` is an audio file, and `context:shader` takes a `.wgsl` shader", call.path),
                        _ => format!("`{}` is not a `.wgsl` shader file", call.path),
                    };
                    self.refuse(script_file, call.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    continue;
                }
                (row.path.to_owned(), row.bytes)
            };
            let counted = self.shown_paths.contains(canonical_path.as_str());
            let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(shader_bytes) };
            let over = if shader_bytes > MAX_ASSET_BYTES {
                Some(format!("`{}` holds {} bytes, and a file is at most {MAX_ASSET_MB} MB", call.path, shader_bytes))
            } else if together > MAX_ASSETS_BYTES {
                Some(format!("with `{}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB", call.path))
            } else {
                None
            };
            if let Some(message) = over {
                self.refuse(script_file, call.span, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
                continue;
            }
            if !counted {
                self.shown_paths.insert(canonical_path);
                self.shown_bytes = together;
            }
        }
        let audio_processors = self.validate_audio_processors(script_file, &analysis.audio_processors);
        if self.meter.out() {
            return None;
        }
        let shared = Rc::new(CachedCanvasScript {
            analysis: Rc::new(analysis),
            audio_processors,
        });
        self.analyzed_scripts.insert(script_file, Some(Rc::clone(&shared)));
        Some(shared)
    }

    /// Validates static `Audio.start("...")` processor scripts and their
    /// transitive static `require("...")` `.luau` helper modules, emitting
    /// unique script paths in post-order (dependencies before dependents) so
    /// hosts register helpers before processors.
    fn validate_audio_processors(
        &mut self,
        caller_file: usize,
        calls: &[crate::luau::AssetCall],
    ) -> Arc<[String]> {
        if calls.is_empty() {
            return Arc::from([]);
        }
        let mut visiting: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut emitted: Vec<String> = Vec::new();
        for call in self.meter.each(calls) {
            self.resolve_audio_processor_script(
                caller_file,
                call.span,
                &call.path,
                &mut visiting,
                &mut visited,
                &mut emitted,
            );
            if self.meter.out() {
                return Arc::from([]);
            }
        }
        Arc::from(emitted)
    }

    fn resolve_audio_processor_script(
        &mut self,
        caller_file: usize,
        span: Span,
        path: &str,
        visiting: &mut std::collections::HashSet<String>,
        visited: &mut HashSet<String>,
        emitted: &mut Vec<String>,
    ) {
        self.meter.charge(1);
        if self.meter.out() {
            return;
        }
        if visiting.contains(path) {
            let message = format!("cyclic `require(\"{path}\")` dependency in audio processor scripts");
            self.refuse(caller_file, span, ids::CANVAS_SHADER_PATH, message, ids::CANVAS_SHADER_PATH.remedy());
            return;
        }
        if visited.contains(path) {
            return;
        }
        let Some(&proc_file) = self.script_files.get(path) else {
            let rows = self.assets;
            self.meter.charge(path.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
            let found = rows.partition_point(|row| row.path < path);
            if rows.get(found).is_some_and(|row| row.path == path) {
                let message = format!("`{path}` is not a `.luau` script file");
                self.refuse(caller_file, span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                return;
            }
            let said = format!("no `.luau` script file in the folder is `{path}`");
            let pick = self.pick(path, |visit| {
                for info in &self.files { // unmetered: each charged by the visit
                    if info.script {
                        visit(info.path, What::Word("a `.luau` script in the folder"));
                    }
                }
            });
            let fix = ids::ASSET_MISSING.remedy();
            match pick {
                Pick::One(name, _) => {
                    let write = words::quoted(name).map(|text| Edit { at: span, text });
                    let message = format!("{said}; `{name}` is a script in the folder");
                    self.raise(Raised { write, ..Raised::new(caller_file, span, ids::ASSET_MISSING, message, fix) });
                }
                Pick::Many(one, two, count) => {
                    let message = match count.saturating_sub(2) {
                        0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                    };
                    self.refuse(caller_file, span, ids::ASSET_MISSING, message, fix);
                }
                Pick::Nothing => self.refuse(caller_file, span, ids::ASSET_MISSING, said, fix),
            }
            return;
        };
        let Some(info) = self.files.get(proc_file) else { return };
        if info.unread {
            return;
        }
        let proc_bytes = u64::try_from(info.text.len()).unwrap_or(u64::MAX);
        let proc_text = info.text;
        if !self.count_shown_asset_bytes(caller_file, span, path, proc_bytes) {
            return;
        }
        visiting.insert(path.to_owned());
        let (requires, computed_requires) = crate::luau::read_audio_processor_requires(proc_text, self.meter);
        if self.meter.out() {
            visiting.remove(path);
            return;
        }
        for req_span in self.meter.each(&computed_requires) {
            let message = "this `require(...)` call in an audio processor does not pass a plain quoted `.luau` script path".to_owned();
            self.refuse(proc_file, *req_span, ids::CANVAS_SHADER_PATH, message, ids::CANVAS_SHADER_PATH.remedy());
        }
        for req in self.meter.each(&requires) {
            self.resolve_audio_processor_script(
                proc_file,
                req.span,
                &req.path,
                visiting,
                visited,
                emitted,
            );
            if self.meter.out() {
                visiting.remove(path);
                return;
            }
        }
        visiting.remove(path);
        if visited.insert(path.to_owned()) {
            emitted.push(path.to_owned());
        }
    }

    /// Checks one input attribute written on a `canvas` against its declared
    /// Luau `Input<...>` kind.
    fn canvas_input_value(
        &mut self,
        component: usize,
        file: usize,
        decl: &crate::luau::DeclaredInput,
        value: &'a syn::Expr,
    ) -> Option<CanvasInputValue> {
        if decl.kind == CanvasInputKind::Image {
            if let syn::ExprKind::Text(path) = &value.kind {
                let row = self.asset_row(file, value.span, path)?;
                let crate::AssetKind::Picture { width, height } = row.kind else {
                    let message = match row.kind {
                        crate::AssetKind::Font => format!("`{path}` is a font, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        crate::AssetKind::Video { .. } => format!("`{path}` is a video, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        crate::AssetKind::Shader => format!("`{path}` is a shader, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        _ => format!("`{path}` is no PNG, JPEG or WebP file whose size the phone reads"),
                    };
                    self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                };
                let (path, width, height) = self.check_picture_limits(file, value.span, row.path, width, height, row.bytes)?;
                return Some(CanvasInputValue::Image(Picture { path, width, height, fit: ImageFit::Fill }));
            }
            if !matches!(&value.kind, syn::ExprKind::Template(_)) {
                let before = self.refusals.len();
                let mut cx = self.cx(Site::Component(component));
                let mut checked = self.expr(&mut cx, value, None);
                if self.refusals.len() == before {
                    self.canonicalize_pkg_asset_expr(file, &mut checked);
                    if self.is_media_picture_shape(&checked.ty) {
                        let label = self.written_at(file, value.span).unwrap_or("still");
                        let message = format!(
                            "`{}` takes a picture path in quotes or a media picture address (`Input<Image>`). `{label}` is a `Picture`: write `{}={label}.address`.",
                            decl.name,
                            decl.name,
                        );
                        let fix = Remedy::written_ways(
                            Written::CanvasInputPicture,
                            format!("Give `{}` `{label}.address` or a quoted picture path.", decl.name),
                            2,
                        );
                        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, fix);
                        return None;
                    }
                    if let Some(candidates) = self.resolve_media_images(component, &checked) {
                        self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Image);
                        let mut resolved: Vec<(String, u32, u32)> = Vec::new();
                        for candidate in self.meter.each(candidates) {
                            let one = match candidate {
                                super::media::ResolvedPictureCandidate::MediaStep(step_idx) => {
                                    let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                        return None;
                                    };
                                    if step.chosen.is_some() {
                                        self.check_picture_limits(file, value.span, &step.address, step.width, step.height, step.bytes)?
                                    } else {
                                        (step.address, step.width, step.height)
                                    }
                                }
                                super::media::ResolvedPictureCandidate::VideoPosterStep(step_idx) => {
                                    let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                        return None;
                                    };
                                    let poster_path = step.poster?;
                                    if step.chosen.is_some() && step.poster_bytes > 0 {
                                        self.check_picture_limits(
                                            file,
                                            value.span,
                                            &poster_path,
                                            step.poster_width,
                                            step.poster_height,
                                            step.poster_bytes,
                                        )?
                                    } else {
                                        (poster_path, step.poster_width, step.poster_height)
                                    }
                                }
                                super::media::ResolvedPictureCandidate::FolderAsset { path, width, height, bytes } => {
                                    self.check_picture_limits(file, value.span, &path, width, height, bytes)?
                                }
                            };
                            resolved.push(one);
                        }
                        if resolved.len() == 1 {
                            let (path, width, height) = resolved.pop()?;
                            return Some(CanvasInputValue::Image(Picture { path, width, height, fit: ImageFit::Fill }));
                        }
                        if resolved.len() > 1 {
                            let message = format!(
                                "`{}` takes a single fixed picture path (`Input<Image>`), and this media expression resolves to {} pictures",
                                decl.name,
                                resolved.len(),
                            );
                            let fix = Remedy::written(
                                Written::CanvasInputMultiImage,
                                format!("Give `{}` a single quoted picture path, as `{}=\"assets/portrait.png\"`.", decl.name, decl.name),
                            );
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, fix);
                            return None;
                        }
                    }
                } else {
                    self.refusals.truncate(before);
                }
            }
            let what = match &value.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!(
                "`{}` takes a picture path in quotes (`Input<Image>` in this canvas's script), and this is {what}",
                decl.name,
            );
            let fix = Remedy::written(
                Written::CanvasInputImage,
                format!("Give `{}` a quoted picture path, as `{}=\"assets/portrait.png\"`.", decl.name, decl.name),
            );
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, fix);
            return None;
        }
        if decl.kind == CanvasInputKind::Video {
            let syn::ExprKind::Text(path) = &value.kind else {
                let what = match &value.kind {
                    syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                    _ => "a value",
                };
                let message = format!(
                    "`{}` takes a video path in quotes (`Input<Video>` in this canvas's script), and this is {what}",
                    decl.name,
                );
                let fix = Remedy::written(
                    Written::CanvasInputVideo,
                    format!("Give `{}` a quoted video path, as `{}=\"assets/clip.mp4\"`.", decl.name, decl.name),
                );
                self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, fix);
                return None;
            };
            let row = self.asset_row(file, value.span, path)?;
            let crate::AssetKind::Video { width, height } = row.kind else {
                let message = match row.kind {
                    crate::AssetKind::Picture { .. } => format!("`{path}` is a picture, and `{}` takes a video (`Input<Video>`)", decl.name),
                    crate::AssetKind::Font => format!("`{path}` is a font, and `{}` takes a video (`Input<Video>`)", decl.name),
                    crate::AssetKind::Shader => format!("`{path}` is a shader, and `{}` takes a video (`Input<Video>`)", decl.name),
                    _ => format!("`{path}` is no MP4, MOV or WebM file whose size the phone reads"),
                };
                self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                return None;
            };
            let (path, width, height) = self.check_video_limits(file, value.span, row.path, width, height, row.bytes)?;
            return Some(CanvasInputValue::Video(VideoAsset { path, width, height }));
        }
        if decl.kind == CanvasInputKind::Component {
            let checked = (|| -> Result<Option<CanvasInputValue>, (String, String)> {
                let syn::ExprKind::Name(target_name) = &value.kind else {
                    let what = match &value.kind {
                        syn::ExprKind::Text(_) => "quoted text",
                        syn::ExprKind::Template(_) => "a template",
                        syn::ExprKind::Call { .. } => "a call",
                        _ => "a value",
                    };
                    return Err((
                        format!(
                            "`{}` takes a component name (`Input<Component>` in this canvas's script), and this is {what}",
                            decl.name,
                        ),
                        format!("Give `{}` a component name without quotes or parentheses, as `{}=Card`.", decl.name, decl.name),
                    ));
                };
                let cx = self.cx(Site::Component(component));
                let target = match self.find(&cx, target_name, Space::Value) {
                    Found::Item(Item::Component(target)) => target,
                    Found::Item(Item::Broken) => return Ok(None),
                    Found::Nothing if self.refused_may_declare(&cx, target_name) => return Ok(None),
                    _ => {
                        return Err((
                            format!(
                                "`{target_name}` is not a component in scope, and `{}` takes a component name (`Input<Component>`)",
                                decl.name,
                            ),
                            format!("Give `{}` a component declared in this file or imported with `use`, as `{}=Card`.", decl.name, decl.name),
                        ));
                    }
                };
                if target == self.root {
                    return Err((
                        format!(
                            "`{target_name}` is the root component and cannot be passed to `{}` (`Input<Component>`)",
                            decl.name,
                        ),
                        format!("Give `{}` a non-root component with a `view`, as `{}=Card`.", decl.name, decl.name),
                    ));
                }
                let Some(info) = self.components.get(target) else {
                    return Ok(None);
                };
                let is_recording = self
                    .meter
                    .each(&info.host_tags)
                    .any(|t| t.library == crate::library::RECORDING && t.tag.text == crate::library::RECORDING_DEVICE);
                if is_recording {
                    return Err((
                        format!(
                            "`{target_name}` is a recording component and cannot be passed to `{}` (`Input<Component>`)",
                            decl.name,
                        ),
                        format!("Give `{}` a regular component with a `view`, as `{}=Card`.", decl.name, decl.name),
                    ));
                }
                if info.view_syntax.is_none() {
                    return Err((
                        format!(
                            "`{target_name}` has no `view`, and `{}` takes a component with a `view` (`Input<Component>`)",
                            decl.name,
                        ),
                        format!("Give `{}` a component with a `view`, as `{}=Card`.", decl.name, decl.name),
                    ));
                }
                if !info.prop_syntax.is_empty() {
                    return Err((
                        format!(
                            "`{target_name}` declares `props`, and `{}` (`Input<Component>`) passes no props",
                            decl.name,
                        ),
                        format!("Give `{}` a component with no `props`, as `{}=Card`.", decl.name, decl.name),
                    ));
                }
                if info.slot.is_some() || !info.named_slots.is_empty() {
                    return Err((
                        format!(
                            "`{target_name}` declares a `slot`, and `{}` (`Input<Component>`) passes no children",
                            decl.name,
                        ),
                        format!("Give `{}` a component without a `slot`, as `{}=Card`.", decl.name, decl.name),
                    ));
                }
                self.uses.push((component, Edge { to: target, at: value.span }));
                Ok(Some(CanvasInputValue::Component(ComponentId(target))))
            })();
            return match checked {
                Ok(found) => found,
                Err((message, fix_text)) => {
                    let fix = Remedy::written(Written::CanvasInputComponent, fix_text);
                    self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, fix);
                    None
                }
            };
        }
        if decl.kind == CanvasInputKind::Color {
            return self
                .look_value(file, Within::Tag(component), &decl.name, words::Takes::Color, value)
                .map(CanvasInputValue::Value);
        }
        let want = match decl.kind {
            CanvasInputKind::Number | CanvasInputKind::Trigger => Ty::Number,
            CanvasInputKind::Boolean => Ty::Boolean,
            CanvasInputKind::String => Ty::Text,
            CanvasInputKind::Color | CanvasInputKind::Image | CanvasInputKind::Video | CanvasInputKind::Component => Ty::Text,
        };
        let mut cx = self.cx(Site::Component(component));
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&want)));
        if expr.ty == Ty::Refused {
            return None;
        }
        if expr.ty != want {
            let got = self.show(&expr.ty);
            let (expected_label, example) = match decl.kind {
                CanvasInputKind::Number => ("a `number`", format!("{}=0.6", decl.name)),
                CanvasInputKind::Boolean => ("a `boolean`", format!("{}=true", decl.name)),
                CanvasInputKind::String => ("a `string`", format!("{}=\"hello\"", decl.name)),
                CanvasInputKind::Trigger => ("a `number` counter for `Input<Trigger>`", format!("{}=pulse_count", decl.name)),
                CanvasInputKind::Color => ("a color", format!("{}=#ff6600", decl.name)),
                CanvasInputKind::Image => ("a quoted picture path", format!("{}=\"assets/portrait.png\"", decl.name)),
                CanvasInputKind::Video => ("a quoted video path", format!("{}=\"assets/clip.mp4\"", decl.name)),
                CanvasInputKind::Component => ("a component name", format!("{}=Card", decl.name)),
            };
            let message = format!(
                "`{}` takes {expected_label} (declared in this canvas's script), and this is {} `{got}`",
                decl.name,
                super::article(&got),
            );
            let fix = Remedy::written(
                Written::CanvasInputValue,
                format!("Give `{}` {expected_label}, as `{example}`.", decl.name),
            );
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, fix);
            return None;
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(CanvasInputValue::Value(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) }))
    }

    /// Refuses an unknown or mistyped attribute on a `canvas` by name, with a
    /// fix naming the script's declared inputs (Levi D20).
    fn canvas_unknown_input(&mut self, file: usize, tag: &str, loaded: &CanvasLoaded, attribute: &syn::Name) {
        let name = attribute.text.as_str();
        let inputs = &loaded.analysis.inputs;
        if inputs.is_empty() {
            let message = format!("`{}` declares no inputs, so `{tag}` takes no attribute `{name}`", loaded.script);
            let fix = Remedy::written_ways(
                Written::CanvasNoInputs,
                format!("Remove `{name}=`, or declare `{name}: Input<...>` in `{}`.", loaded.script),
                2,
            );
            self.refuse(file, attribute.span, ids::CANVAS_UNKNOWN_INPUT, message, fix);
            return;
        }
        let mut declared_list = String::new();
        for (idx, input) in self.meter.each(inputs).enumerate() {
            if idx > 0 {
                declared_list.push_str(", ");
            }
            declared_list.push('`');
            declared_list.push_str(&input.name);
            declared_list.push('`');
        }
        let pick = self.pick(name, |visit| {
            for input in inputs { // unmetered: each charged by the visit
                visit(input.name.as_str(), What::Word("an input of this script"));
            }
        });
        let (message, fix_text, write) = match pick {
            Pick::One(suggested, _) => (
                format!("`{}` declares no input `{name}`; it declares `{suggested}`", loaded.script),
                format!("This script declares: {declared_list}. Write `{suggested}=...`, or remove `{name}=`."),
                Some(Edit { at: attribute.span, text: suggested.to_owned() }),
            ),
            Pick::Many(_, _, _) | Pick::Nothing => (
                format!("`{}` declares no input `{name}`", loaded.script),
                format!("This script declares: {declared_list}. Write one of those, or remove `{name}=`."),
                None,
            ),
        };
        let fix = Remedy::written_ways(Written::CanvasUnknownInput, fix_text, 2);
        self.raise(Raised { write, ..Raised::new(file, attribute.span, ids::CANVAS_UNKNOWN_INPUT, message, fix) });
    }

    /// Resolves and analyzes a `.luau` `scene3d` script path, enforcing the
    /// folder's asset byte limits and checking `Scene3D<Inputs, Events>`,
    /// static asset calls, static `:emit(...)` calls, and static `mat:set(...)`
    /// uniform names.
    fn scene3d_script(&mut self, file: usize, written: &'a syn::Expr) -> Option<Scene3dLoaded> {
        let syn::ExprKind::Text(path) = &written.kind else {
            let what = match &written.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!("a `{}` names its script in quoted text, and this is {what}", crate::library::SCENE3D);
            self.refuse(file, written.span, ids::SCENE3D_SOURCE, message, ids::SCENE3D_SOURCE.remedy());
            return None;
        };
        let Some(&script_file) = self.script_files.get(path.as_str()) else {
            let rows = self.assets;
            self.meter.charge(path.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
            let found = rows.partition_point(|row| row.path < path.as_str());
            if rows.get(found).is_some_and(|row| row.path == path.as_str()) {
                let message = format!("`{path}` is not a `.luau` scene script");
                self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                return None;
            }
            let said = format!("no `.luau` script file in the folder is `{path}`");
            let pick = self.pick(path, |visit| {
                for info in &self.files { // unmetered: each charged by the visit
                    if info.script {
                        visit(info.path, What::Word("a `.luau` script in the folder"));
                    }
                }
            });
            let fix = ids::ASSET_MISSING.remedy();
            match pick {
                Pick::One(name, _) => {
                    let write = words::quoted(name).map(|text| Edit { at: written.span, text });
                    let message = format!("{said}; `{name}` is a script in the folder");
                    self.raise(Raised { write, ..Raised::new(file, written.span, ids::ASSET_MISSING, message, fix) });
                }
                Pick::Many(one, two, count) => {
                    let message = match count.saturating_sub(2) {
                        0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                    };
                    self.refuse(file, written.span, ids::ASSET_MISSING, message, fix);
                }
                Pick::Nothing => self.refuse(file, written.span, ids::ASSET_MISSING, said, fix),
            }
            return None;
        };
        let Some(info) = self.files.get(script_file) else { return None };
        if info.unread {
            return None;
        }
        let script_bytes = u64::try_from(info.text.len()).unwrap_or(u64::MAX);
        if !self.count_shown_asset_bytes(file, written.span, path, script_bytes) {
            return None;
        }
        let cached = self.analyze_scene3d_script(script_file)?;
        Some(Scene3dLoaded {
            script: path.clone(),
            cached,
        })
    }

    pub(in crate::check) fn count_shown_asset_bytes(&mut self, file: usize, span: Span, path: &str, bytes: u64) -> bool {
        let counted = self.shown_paths.contains(path);
        let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(bytes) };
        let over = if bytes > MAX_ASSET_BYTES {
            Some(format!("`{path}` holds {bytes} bytes, and a file is at most {MAX_ASSET_MB} MB"))
        } else if together > MAX_ASSETS_BYTES {
            Some(format!("with `{path}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB"))
        } else {
            None
        };
        if let Some(message) = over {
            self.refuse(file, span, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
            return false;
        }
        if !counted {
            self.shown_paths.insert(path.to_owned());
            self.shown_bytes = together;
        }
        true
    }

    /// Validates a `.wgsl` file as a `Material3D` hook shader (`/// @hook material3d`
    /// or `fn fs_material`), running `analyze_wgsl` and enforcing asset byte limits.
    fn validate_material3d_shader(&mut self, file: usize, span: Span, path: &str) -> Option<Rc<crate::wgsl::WgslAnalysis>> {
        let Some(&shader_file) = self.shader_files.get(path) else {
            let rows = self.assets;
            self.meter.charge(path.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
            let found = rows.partition_point(|row| row.path < path);
            if let Some(row) = rows.get(found).filter(|row| row.path == path) {
                if row.kind != crate::AssetKind::Shader {
                    let message = format!("`{path}` is not a `.wgsl` `Material3D` shader file");
                    self.refuse(file, span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                let message = format!("`{path}` was handed in only as an asset header, not as WGSL source text");
                self.refuse(file, span, ids::SCENE3D_SOURCE, message, ids::SCENE3D_SOURCE.remedy());
                return None;
            }
            let said = format!("no `.wgsl` shader of the folder is `{path}`");
            let pick = self.pick(path, |visit| {
                for info in self.files.iter() { // unmetered: each charged by the visit
                    if info.shader {
                        visit(info.path, What::Word("a shader of the folder"));
                    }
                }
            });
            let fix = ids::ASSET_MISSING.remedy();
            match pick {
                Pick::One(name, _) => {
                    let write = words::quoted(name).map(|text| Edit { at: span, text });
                    let message = format!("{said}; `{name}` is a shader in the folder");
                    self.raise(Raised { write, ..Raised::new(file, span, ids::ASSET_MISSING, message, fix) });
                }
                Pick::Many(one, two, count) => {
                    let message = match count.saturating_sub(2) {
                        0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                    };
                    self.refuse(file, span, ids::ASSET_MISSING, message, fix);
                }
                Pick::Nothing => self.refuse(file, span, ids::ASSET_MISSING, said, fix),
            }
            return None;
        };
        let Some(info) = self.files.get(shader_file) else { return None };
        if info.unread {
            return None;
        }
        let shader_bytes = u64::try_from(info.text.len()).unwrap_or(u64::MAX);
        if !self.count_shown_asset_bytes(file, span, path, shader_bytes) {
            return None;
        }
        let wgsl = self.analyze_wgsl(shader_file)?;
        if !wgsl.is_material3d_hook {
            let message = format!(
                "`{path}` is not a `Material3D` hook shader: add `/// @hook material3d` and `fn fs_material(in: NuxFrag3d) -> NuxMaterialOut`"
            );
            self.refuse(file, span, ids::SCENE3D_SCRIPT_KIND, message, ids::SCENE3D_SCRIPT_KIND.remedy());
            return None;
        }
        Some(wgsl)
    }

    /// Analyzes a `.luau` `scene3d` script file once, reporting its script-level
    /// problems and checking all static asset calls, `:emit(...)` names, and
    /// `mat:set(...)` uniform names on the script's own lines.
    fn analyze_scene3d_script(&mut self, script_file: usize) -> Option<Rc<CachedScene3dScript>> {
        if let Some(cached) = self.analyzed_scene3d_scripts.get(&script_file) {
            return cached.as_ref().map(Rc::clone);
        }
        let text = self.files.get(script_file).map(|info| info.text)?;
        let analysis = crate::luau::read_scene3d(text, self.meter);
        if self.meter.out() {
            return None;
        }
        for problem in self.meter.each(&analysis.problems) {
            match problem {
                crate::luau::Scene3dProblem::NotScene3d { span, detail }
                | crate::luau::Scene3dProblem::BadTypeAlias { span, detail } => {
                    self.refuse(script_file, *span, ids::SCENE3D_SCRIPT_KIND, detail.clone(), ids::SCENE3D_SCRIPT_KIND.remedy());
                }
                crate::luau::Scene3dProblem::UnsupportedInput { span, name, found } => {
                    let message = format!(
                        "input `{name}` uses `Input<{found}>`, and a `scene3d` supports `number`, `boolean`, `string`, `Color`, `Trigger`, `Image`, `Video`, `Model3d`, `Material3d`, and `Audio`"
                    );
                    self.refuse(script_file, *span, ids::SCENE3D_SCRIPT_KIND, message, ids::SCENE3D_SCRIPT_KIND.remedy());
                }
                crate::luau::Scene3dProblem::UnsupportedEvent { span, name, found } => {
                    let message = format!(
                        "event `{name}` uses `{found}`, and a `scene3d` supports `Event`, `Event<number>`, `Event<boolean>`, and `Event<string>`"
                    );
                    self.refuse(script_file, *span, ids::SCENE3D_SCRIPT_KIND, message, ids::SCENE3D_SCRIPT_KIND.remedy());
                }
                crate::luau::Scene3dProblem::DuplicateName { span, name, first } => {
                    let message = format!("`{name}` is declared twice in this `scene3d` script's `Inputs` / `Events`");
                    let mut raised = Raised::new(script_file, *span, ids::SCENE3D_INPUT_NAME, message, ids::SCENE3D_INPUT_NAME.remedy());
                    raised.also.push(Seen { file: script_file, at: *first, note: format!("first declared `{name}` here") });
                    self.raise(raised);
                }
                crate::luau::Scene3dProblem::ReservedName { span, name } => {
                    let message = format!(
                        "`{name}` shares a name with one of `scene3d`'s own attributes or controller callbacks"
                    );
                    self.refuse(script_file, *span, ids::SCENE3D_INPUT_NAME, message, ids::SCENE3D_INPUT_NAME.remedy());
                }
                crate::luau::Scene3dProblem::ComputedAsset { span, kind } => {
                    let message = format!("this `scene:{kind}(...)` call does not pass a plain quoted asset path");
                    self.refuse(script_file, *span, ids::SCENE3D_ASSET_PATH, message, ids::SCENE3D_ASSET_PATH.remedy());
                }
                crate::luau::Scene3dProblem::ComputedAudioProcessor { span } => {
                    let message = "this `Audio.start(...)` call does not pass a plain quoted `.luau` audio processor path".to_owned();
                    self.refuse(script_file, *span, ids::SCENE3D_ASSET_PATH, message, ids::SCENE3D_ASSET_PATH.remedy());
                }
                crate::luau::Scene3dProblem::ComputedEmit { span } => {
                    let message = "this `scene:emit(...)` call does not pass a plain quoted event name".to_owned();
                    self.refuse(script_file, *span, ids::SCENE3D_EVENT_NAME, message, ids::SCENE3D_EVENT_NAME.remedy());
                }
            }
        }

        let mut models = Vec::new();
        let mut seen_models: HashSet<String> = HashSet::new();
        for call in self.meter.each(&analysis.models) {
            let Some(row) = self.asset_row(script_file, call.span, &call.path) else { continue };
            if row.kind != crate::AssetKind::Model3d {
                let message = format!("`{}` is not a binary glTF (`.glb`) 3D model", call.path);
                self.refuse(script_file, call.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                continue;
            }
            if !self.count_shown_asset_bytes(script_file, call.span, row.path, row.bytes) {
                continue;
            }
            if seen_models.insert(row.path.to_owned()) {
                models.push(row.path.to_owned());
            }
        }

        let mut materials = Vec::new();
        let mut seen_materials: HashSet<String> = HashSet::new();
        let mut analyzed_materials: HashMap<String, Rc<crate::wgsl::WgslAnalysis>> = HashMap::new();
        for call in self.meter.each(&analysis.materials) {
            let Some(wgsl) = self.validate_material3d_shader(script_file, call.span, &call.path) else {
                continue;
            };
            analyzed_materials.insert(call.path.clone(), wgsl);
            if seen_materials.insert(call.path.clone()) {
                materials.push(call.path.clone());
            }
        }

        let mut images = Vec::new();
        let mut seen_images: HashSet<String> = HashSet::new();
        for call in self.meter.each(&analysis.images) {
            let Some(row) = self.asset_row(script_file, call.span, &call.path) else { continue };
            let crate::AssetKind::Picture { width, height } = row.kind else {
                let message = match row.kind {
                    crate::AssetKind::Font => format!("`{}` is a font, and `scene:image` takes a picture", call.path),
                    crate::AssetKind::Video { .. } => format!("`{}` is a video, and `scene:image` takes a picture", call.path),
                    crate::AssetKind::Shader => format!("`{}` is a shader, and `scene:image` takes a picture", call.path),
                    crate::AssetKind::Model3d => format!("`{}` is a 3D model, and `scene:image` takes a picture", call.path),
                    crate::AssetKind::Audio => format!("`{}` is an audio file, and `scene:image` takes a picture", call.path),
                    _ => format!("`{}` is no PNG, JPEG or WebP file whose size the phone reads", call.path),
                };
                self.refuse(script_file, call.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                continue;
            };
            let Some((path, width, height)) = self.check_picture_limits(script_file, call.span, row.path, width, height, row.bytes) else {
                continue;
            };
            if seen_images.insert(path.clone()) {
                images.push(Picture { path, width, height, fit: ImageFit::Fill });
            }
        }

        let mut audio: Vec<String> = Vec::new();
        let mut seen_audio: HashSet<String> = HashSet::new();
        for call in self.meter.each(&analysis.audio) {
            let Some(row) = self.asset_row(script_file, call.span, &call.path) else { continue };
            if row.kind != crate::AssetKind::Audio {
                let message = match row.kind {
                    crate::AssetKind::Picture { .. } => format!("`{}` is a picture, and `scene:audio` takes an audio file", call.path),
                    crate::AssetKind::Font => format!("`{}` is a font, and `scene:audio` takes an audio file", call.path),
                    crate::AssetKind::Video { .. } => format!("`{}` is a video, and `scene:audio` takes an audio file", call.path),
                    crate::AssetKind::Shader => format!("`{}` is a shader, and `scene:audio` takes an audio file", call.path),
                    crate::AssetKind::Model3d => format!("`{}` is a 3D model, and `scene:audio` takes an audio file", call.path),
                    _ => format!("`{}` is not a supported audio file (`.wav`, `.mp3`, `.ogg`, `.m4a`, `.aac`, or `.flac`)", call.path),
                };
                self.refuse(script_file, call.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                continue;
            }
            if !self.count_shown_asset_bytes(script_file, call.span, row.path, row.bytes) {
                continue;
            }
            if seen_audio.insert(row.path.to_owned()) {
                audio.push(row.path.to_owned());
            }
        }

        if analysis.contract_known {
            for emit_call in self.meter.each(&analysis.emits) {
                if analysis.event_by_name(&emit_call.event).is_none() {
                    let pick = self.pick(&emit_call.event, |visit| {
                        for ev in &analysis.events { // unmetered: each charged by the visit
                            visit(ev.name.as_str(), What::Word("an event in `Events`"));
                        }
                    });
                    let message = match pick {
                        Pick::One(suggested, _) => format!(
                            "`scene:emit(\"{}\", ...)` names no declared event; `Events` declares `{suggested}`",
                            emit_call.event
                        ),
                        _ if analysis.events.is_empty() => format!(
                            "`scene:emit(\"{}\", ...)` names an undeclared event, and this script declares no `Events`",
                            emit_call.event
                        ),
                        _ => format!(
                            "`scene:emit(\"{}\", ...)` names no event declared in this script's `Events`",
                            emit_call.event
                        ),
                    };
                    self.refuse(script_file, emit_call.span, ids::SCENE3D_UNKNOWN_EVENT, message, ids::SCENE3D_UNKNOWN_EVENT.remedy());
                }
            }
        }

        for set_call in self.meter.each(&analysis.material_sets) {
            let Some(wgsl) = analyzed_materials.get(set_call.material_path.as_str()) else {
                continue;
            };
            if wgsl.input_by_name(&set_call.uniform_name).is_none() {
                let pick = self.pick(&set_call.uniform_name, |visit| {
                    for input in &wgsl.inputs { // unmetered: each charged by the visit
                        visit(input.name.as_str(), What::Word("a uniform in `struct Inputs`"));
                    }
                });
                let message = match pick {
                    Pick::One(suggested, _) => format!(
                        "`{}` declares no uniform `{}` in `struct Inputs`; it declares `{suggested}`",
                        set_call.material_path, set_call.uniform_name
                    ),
                    _ => format!(
                        "`{}` declares no uniform `{}` in `struct Inputs`",
                        set_call.material_path, set_call.uniform_name
                    ),
                };
                self.refuse(
                    script_file,
                    set_call.span,
                    ids::MATERIAL3D_UNKNOWN_UNIFORM,
                    message,
                    ids::MATERIAL3D_UNKNOWN_UNIFORM.remedy(),
                );
            }
        }

        let audio_processors = self.validate_audio_processors(script_file, &analysis.audio_processors);
        if self.meter.out() {
            return None;
        }
        let shared = Rc::new(CachedScene3dScript {
            analysis: Rc::new(analysis),
            models: models.into(),
            materials: materials.into(),
            images,
            audio: audio.into(),
            audio_processors,
        });
        self.analyzed_scene3d_scripts.insert(script_file, Some(Rc::clone(&shared)));
        Some(shared)
    }

    /// Checks one input attribute written on a `scene3d` against its declared
    /// Luau `Input<...>` kind.
    fn scene3d_input_value(
        &mut self,
        component: usize,
        file: usize,
        decl: &crate::luau::Scene3dDeclaredInput,
        value: &'a syn::Expr,
        extra_audio: &mut Vec<String>,
    ) -> Option<Scene3dInputValue> {
        if decl.kind == Scene3dInputKind::Image {
            if let syn::ExprKind::Text(path) = &value.kind {
                let row = self.asset_row(file, value.span, path)?;
                let crate::AssetKind::Picture { width, height } = row.kind else {
                    let message = match row.kind {
                        crate::AssetKind::Font => format!("`{path}` is a font, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        crate::AssetKind::Video { .. } => format!("`{path}` is a video, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        crate::AssetKind::Shader => format!("`{path}` is a shader, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        crate::AssetKind::Model3d => format!("`{path}` is a 3D model, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        crate::AssetKind::Audio => format!("`{path}` is an audio file, and `{}` takes a picture (`Input<Image>`)", decl.name),
                        _ => format!("`{path}` is no PNG, JPEG or WebP file whose size the phone reads"),
                    };
                    self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                };
                let (path, width, height) = self.check_picture_limits(file, value.span, row.path, width, height, row.bytes)?;
                return Some(Scene3dInputValue::Image(Picture { path, width, height, fit: ImageFit::Fill }));
            }
            if !matches!(&value.kind, syn::ExprKind::Template(_)) {
                let before = self.refusals.len();
                let mut cx = self.cx(Site::Component(component));
                let mut checked = self.expr(&mut cx, value, None);
                if self.refusals.len() == before {
                    self.canonicalize_pkg_asset_expr(file, &mut checked);
                    if self.is_media_picture_shape(&checked.ty) {
                        let label = self.written_at(file, value.span).unwrap_or("still");
                        let message = format!(
                            "`{}` takes a picture path in quotes or a media picture address (`Input<Image>`). `{label}` is a `Picture`: write `{}={label}.address`.",
                            decl.name,
                            decl.name,
                        );
                        self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                        return None;
                    }
                    if let Some(candidates) = self.resolve_media_images(component, &checked) {
                        self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Image);
                        let mut resolved: Vec<(String, u32, u32)> = Vec::new();
                        for candidate in self.meter.each(candidates) {
                            let one = match candidate {
                                super::media::ResolvedPictureCandidate::MediaStep(step_idx) => {
                                    let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                        return None;
                                    };
                                    if step.chosen.is_some() {
                                        self.check_picture_limits(file, value.span, &step.address, step.width, step.height, step.bytes)?
                                    } else {
                                        (step.address, step.width, step.height)
                                    }
                                }
                                super::media::ResolvedPictureCandidate::VideoPosterStep(step_idx) => {
                                    let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                        return None;
                                    };
                                    let poster_path = step.poster?;
                                    if step.chosen.is_some() && step.poster_bytes > 0 {
                                        self.check_picture_limits(
                                            file,
                                            value.span,
                                            &poster_path,
                                            step.poster_width,
                                            step.poster_height,
                                            step.poster_bytes,
                                        )?
                                    } else {
                                        (poster_path, step.poster_width, step.poster_height)
                                    }
                                }
                                super::media::ResolvedPictureCandidate::FolderAsset { path, width, height, bytes } => {
                                    self.check_picture_limits(file, value.span, &path, width, height, bytes)?
                                }
                            };
                            resolved.push(one);
                        }
                        if resolved.len() == 1 {
                            let (path, width, height) = resolved.pop()?;
                            return Some(Scene3dInputValue::Image(Picture { path, width, height, fit: ImageFit::Fill }));
                        }
                        if resolved.len() > 1 {
                            let message = format!(
                                "`{}` takes a single fixed picture path (`Input<Image>`), and this media expression resolves to {} pictures",
                                decl.name,
                                resolved.len(),
                            );
                            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                            return None;
                        }
                    }
                } else {
                    self.refusals.truncate(before);
                }
            }
            let what = match &value.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!(
                "`{}` takes a picture path in quotes (`Input<Image>` in this scene3d's script), and this is {what}",
                decl.name,
            );
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        if decl.kind == Scene3dInputKind::Video {
            let syn::ExprKind::Text(path) = &value.kind else {
                let what = match &value.kind {
                    syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                    _ => "a value",
                };
                let message = format!(
                    "`{}` takes a video path in quotes (`Input<Video>` in this scene3d's script), and this is {what}",
                    decl.name,
                );
                self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                return None;
            };
            let row = self.asset_row(file, value.span, path)?;
            let crate::AssetKind::Video { width, height } = row.kind else {
                let message = match row.kind {
                    crate::AssetKind::Picture { .. } => format!("`{path}` is a picture, and `{}` takes a video (`Input<Video>`)", decl.name),
                    crate::AssetKind::Font => format!("`{path}` is a font, and `{}` takes a video (`Input<Video>`)", decl.name),
                    crate::AssetKind::Shader => format!("`{path}` is a shader, and `{}` takes a video (`Input<Video>`)", decl.name),
                    crate::AssetKind::Model3d => format!("`{path}` is a 3D model, and `{}` takes a video (`Input<Video>`)", decl.name),
                    crate::AssetKind::Audio => format!("`{path}` is an audio file, and `{}` takes a video (`Input<Video>`)", decl.name),
                    _ => format!("`{path}` is no MP4, MOV or WebM file whose size the phone reads"),
                };
                self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                return None;
            };
            let (path, width, height) = self.check_video_limits(file, value.span, row.path, width, height, row.bytes)?;
            return Some(Scene3dInputValue::Video(VideoAsset { path, width, height }));
        }
        if decl.kind == Scene3dInputKind::Model3d {
            if let syn::ExprKind::Text(path) = &value.kind {
                let row = self.asset_row(file, value.span, path)?;
                if row.kind != crate::AssetKind::Model3d {
                    let message = format!("`{path}` is not a binary glTF (`.glb`) 3D model (`Input<Model3d>`)");
                    self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if !self.count_shown_asset_bytes(file, value.span, row.path, row.bytes) {
                    return None;
                }
                return Some(Scene3dInputValue::Model3d(row.path.to_owned()));
            }
            if !matches!(&value.kind, syn::ExprKind::Template(_)) {
                let before = self.refusals.len();
                let mut cx = self.cx(Site::Component(component));
                let checked = self.expr(&mut cx, value, None);
                if self.refusals.len() == before {
                    if self.is_media_model3d_shape(&checked.ty) {
                        let label = self.written_at(file, value.span).unwrap_or("mesh");
                        let message = format!(
                            "`{}` takes a `.glb` model path in quotes or a media model3d address (`Input<Model3d>`). `{label}` is a `Model3D`: write `{}={label}.address`.",
                            decl.name,
                            decl.name,
                        );
                        self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                        return None;
                    }
                    if let Some(candidates) = self.resolve_media_model3d(component, &checked) {
                        self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Model3d);
                        let mut resolved: Vec<String> = Vec::new();
                        for candidate in self.meter.each(candidates) {
                            let path = match candidate {
                                super::media::ResolvedModel3dCandidate::MediaStep(step_idx) => {
                                    let Some((address, is_chosen, bytes)) = self
                                        .media_steps
                                        .get(step_idx)
                                        .and_then(|step| {
                                            self.meter
                                                .charge(step.address.len().max(1))
                                                .then(|| (step.address.clone(), step.chosen.is_some(), step.bytes))
                                        })
                                    else {
                                        return None;
                                    };
                                    if is_chosen
                                        && !self.count_shown_asset_bytes(file, value.span, &address, bytes)
                                    {
                                        return None;
                                    }
                                    address
                                }
                                super::media::ResolvedModel3dCandidate::FolderAsset { path, bytes } => {
                                    if !self.count_shown_asset_bytes(file, value.span, &path, bytes) {
                                        return None;
                                    }
                                    path
                                }
                            };
                            resolved.push(path);
                        }
                        if resolved.len() == 1 {
                            return resolved.pop().map(Scene3dInputValue::Model3d);
                        }
                        if resolved.len() > 1 {
                            let message = format!(
                                "`{}` takes a single fixed `.glb` model path (`Input<Model3d>`), and this media expression resolves to {} 3D models",
                                decl.name,
                                resolved.len(),
                            );
                            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                            return None;
                        }
                    }
                } else {
                    self.refusals.truncate(before);
                }
            }
            let what = match &value.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!(
                "`{}` takes a `.glb` model path in quotes (`Input<Model3d>` in this scene3d's script), and this is {what}",
                decl.name,
            );
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        if decl.kind == Scene3dInputKind::Material3d {
            let syn::ExprKind::Text(path) = &value.kind else {
                let what = match &value.kind {
                    syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                    _ => "a value",
                };
                let message = format!(
                    "`{}` takes a `.wgsl` `Material3D` path in quotes (`Input<Material3d>` in this scene3d's script), and this is {what}",
                    decl.name,
                );
                self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                return None;
            };
            let _wgsl = self.validate_material3d_shader(file, value.span, path)?;
            return Some(Scene3dInputValue::Material3d(path.clone()));
        }
        if decl.kind == Scene3dInputKind::Audio {
            if let syn::ExprKind::Text(path) = &value.kind {
                let row = self.asset_row(file, value.span, path)?;
                if row.kind != crate::AssetKind::Audio {
                    let message = match row.kind {
                        crate::AssetKind::Picture { .. } => format!("`{path}` is a picture, and `{}` takes an audio file (`Input<Audio>`)", decl.name),
                        crate::AssetKind::Font => format!("`{path}` is a font, and `{}` takes an audio file (`Input<Audio>`)", decl.name),
                        crate::AssetKind::Video { .. } => format!("`{path}` is a video, and `{}` takes an audio file (`Input<Audio>`)", decl.name),
                        crate::AssetKind::Shader => format!("`{path}` is a shader, and `{}` takes an audio file (`Input<Audio>`)", decl.name),
                        crate::AssetKind::Model3d => format!("`{path}` is a 3D model, and `{}` takes an audio file (`Input<Audio>`)", decl.name),
                        _ => format!("`{path}` is not a supported audio file (`.wav`, `.mp3`, `.ogg`, `.m4a`, `.aac`, or `.flac`)"),
                    };
                    self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if !self.count_shown_asset_bytes(file, value.span, row.path, row.bytes) {
                    return None;
                }
                extra_audio.push(row.path.to_owned());
                let fixed_expr = out::Expr {
                    span: value.span,
                    ty: Ty::Text,
                    kind: out::ExprKind::Text(row.path.to_owned()),
                };
                return Some(Scene3dInputValue::Value(Shown::Fixed(fixed_expr)));
            }
            if !matches!(&value.kind, syn::ExprKind::Template(_)) {
                let before = self.refusals.len();
                let mut cx = self.cx(Site::Component(component));
                let checked = self.expr(&mut cx, value, None);
                if self.refusals.len() == before {
                    if self.is_media_audio_shape(&checked.ty) {
                        let label = self.written_at(file, value.span).unwrap_or("clip");
                        let message = format!(
                            "`{}` takes an audio path in quotes or a media audio address (`Input<Audio>`). `{label}` is an `Audio`: write `{}={label}.address`.",
                            decl.name,
                            decl.name,
                        );
                        self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                        return None;
                    }
                    if let Some(candidates) = self.resolve_media_audios(component, &checked) {
                        self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Audio);
                        let mut resolved: Vec<String> = Vec::new();
                        for candidate in self.meter.each(candidates) {
                            let path = match candidate {
                                super::media::ResolvedAudioCandidate::MediaStep(step_idx) => {
                                    let (address, is_chosen, bytes) = self
                                        .media_steps
                                        .get(step_idx)
                                        .and_then(|step| {
                                            self.meter
                                                .charge(step.address.len().max(1))
                                                .then(|| (step.address.clone(), step.chosen.is_some(), step.bytes))
                                        })?;
                                    if is_chosen
                                        && !self.count_shown_asset_bytes(file, value.span, &address, bytes)
                                    {
                                        return None;
                                    }
                                    address
                                }
                                super::media::ResolvedAudioCandidate::FolderAsset { path, bytes } => {
                                    if !self.count_shown_asset_bytes(file, value.span, &path, bytes) {
                                        return None;
                                    }
                                    path
                                }
                            };
                            extra_audio.push(path.clone());
                            resolved.push(path);
                        }
                        if resolved.len() == 1 {
                            let single_path = resolved.pop()?;
                            let fixed_expr = out::Expr {
                                span: value.span,
                                ty: Ty::Text,
                                kind: out::ExprKind::Text(single_path),
                            };
                            return Some(Scene3dInputValue::Value(Shown::Fixed(fixed_expr)));
                        }
                        if resolved.len() > 1 {
                            return Some(Scene3dInputValue::Value(Shown::Bound(checked)));
                        }
                    }
                } else {
                    self.refusals.truncate(before);
                }
            }
            let what = match &value.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!(
                "`{}` takes an audio path in quotes or a media audio address (`Input<Audio>` in this scene3d's script), and this is {what}",
                decl.name,
            );
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        if decl.kind == Scene3dInputKind::Color {
            return self
                .look_value(file, Within::Tag(component), &decl.name, words::Takes::Color, value)
                .map(Scene3dInputValue::Value);
        }
        let want = match decl.kind {
            Scene3dInputKind::Number | Scene3dInputKind::Trigger => Ty::Number,
            Scene3dInputKind::Boolean => Ty::Boolean,
            Scene3dInputKind::String => Ty::Text,
            Scene3dInputKind::Color
            | Scene3dInputKind::Image
            | Scene3dInputKind::Video
            | Scene3dInputKind::Model3d
            | Scene3dInputKind::Material3d
            | Scene3dInputKind::Audio => Ty::Text,
        };
        let mut cx = self.cx(Site::Component(component));
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&want)));
        if expr.ty == Ty::Refused {
            return None;
        }
        if expr.ty != want {
            let got = self.show(&expr.ty);
            let expected_label = match decl.kind {
                Scene3dInputKind::Number => "a `number`",
                Scene3dInputKind::Boolean => "a `boolean`",
                Scene3dInputKind::String => "a `string`",
                Scene3dInputKind::Trigger => "a `number` counter for `Input<Trigger>`",
                Scene3dInputKind::Color => "a color",
                Scene3dInputKind::Image => "a quoted picture path",
                Scene3dInputKind::Video => "a quoted video path",
                Scene3dInputKind::Model3d => "a quoted `.glb` model path",
                Scene3dInputKind::Material3d => "a quoted `.wgsl` material path",
                Scene3dInputKind::Audio => "a quoted audio path",
            };
            let message = format!(
                "`{}` takes {expected_label} (declared in this scene3d's script), and this is {} `{got}`",
                decl.name,
                super::article(&got),
            );
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(Scene3dInputValue::Value(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) }))
    }

    fn scene3d_event_action(
        &mut self,
        component: usize,
        decl: &crate::luau::Scene3dDeclaredEvent,
        value: &'a syn::Expr,
    ) -> Option<Press> {
        match decl.kind {
            Scene3dEventKind::None => self.press(component, value),
            Scene3dEventKind::Number => self.scene3d_typed_event(component, value, ChangeKind::Number),
            Scene3dEventKind::Boolean => self.scene3d_typed_event(component, value, ChangeKind::Bool),
            Scene3dEventKind::String => self.scene3d_typed_event(component, value, ChangeKind::Text),
        }
    }

    fn scene3d_typed_event(&mut self, component: usize, value: &'a syn::Expr, kind: ChangeKind) -> Option<Press> {
        let mut cx = self.later(Site::Component(component));
        let span = value.span;
        let (name, arguments) = called(value).unwrap_or(("", &[]));
        match self.runnable(&cx, value, true, true, super::flow::Offer::Scene3dEvent(component, kind))? {
            Runnable::Request(_) => None,
            Runnable::Action(action) => {
                let count = self.receive_count(Some(component), action);
                let last = count.checked_sub(1).map(|last| self.receive(Some(component), action, last));
                let written = event_value(last.as_ref(), count, kind)?;
                let arguments = self.in_order(&mut cx, span, name, arguments, written, move |checker: &Self, index| {
                    (checker.receive(Some(component), action, index), checker.receives_why(Some(component), action, index))
                });
                Some(Press::Action { span, action, arguments })
            }
            Runnable::Prop(prop) => {
                let takes = self.prop_takes(&cx, name, span, prop)?;
                let written = event_value(takes.last(), takes.len(), kind)?;
                let expected = self.action_prop_why(Some(component), prop);
                let arguments = self.in_order(&mut cx, span, name, arguments, written, move |_: &Self, index| {
                    (takes.get(index).cloned().unwrap_or_else(poison), expected)
                });
                Some(Press::Prop { span, prop, arguments })
            }
        }
    }

    pub(super) fn scene3d_event_verdict(&self, at: Span, name: &str, last: Option<&Ty>, kind: ChangeKind) -> super::near::Verdict {
        let (want, desc) = match kind {
            ChangeKind::Text => (Ty::Text, "a `string`"),
            ChangeKind::Bool => (Ty::Boolean, "a `boolean`"),
            ChangeKind::Number => (Ty::Number, "a `number`"),
        };
        let takes = match last {
            Some(ty) if *ty == want => return super::near::Verdict::Takes,
            Some(ty) if is_poison(ty) => return super::near::Verdict::Takes,
            Some(ty) => format!("a `{}` last", self.show(ty)),
            None => "nothing".to_string(),
        };
        let message = format!("this `scene3d` event runs its action with {desc} last, and `{name}` takes {takes}");
        super::near::Verdict::Refused(super::near::Said {
            at,
            kind: ids::SCENE3D_EVENT_ACTION,
            message,
            fix: ids::SCENE3D_EVENT_ACTION.remedy(),
        })
    }

    /// Refuses an unknown or mistyped attribute on a `scene3d` by name, offering
    /// an edit when a unique declared input or event matches closely.
    fn scene3d_unknown_input(&mut self, file: usize, tag: &str, loaded: &Scene3dLoaded, attribute: &syn::Name) {
        let name = attribute.text.as_str();
        let inputs = &loaded.cached.analysis.inputs;
        let events = &loaded.cached.analysis.events;
        if inputs.is_empty() && events.is_empty() {
            let message = format!("`{}` declares no inputs or events, so `{tag}` takes no attribute `{name}`", loaded.script);
            self.refuse(file, attribute.span, ids::SCENE3D_UNKNOWN_INPUT, message, ids::SCENE3D_UNKNOWN_INPUT.remedy());
            return;
        }
        let pick = self.pick(name, |visit| {
            for input in inputs { // unmetered: each charged by the visit
                visit(input.name.as_str(), What::Word("an input of this script"));
            }
            for ev in events { // unmetered: each charged by the visit
                visit(ev.name.as_str(), What::Word("an event of this script"));
            }
        });
        let (message, write) = match pick {
            Pick::One(suggested, _) => (
                format!("`{}` declares no input or event `{name}`; it declares `{suggested}`", loaded.script),
                Some(Edit { at: attribute.span, text: suggested.to_owned() }),
            ),
            Pick::Many(_, _, _) | Pick::Nothing => (
                format!("`{}` declares no input or event `{name}`", loaded.script),
                None,
            ),
        };
        self.raise(Raised {
            write,
            ..Raised::new(file, attribute.span, ids::SCENE3D_UNKNOWN_INPUT, message, ids::SCENE3D_UNKNOWN_INPUT.remedy())
        });
    }

    fn scene3d_bool_attr(&mut self, component: usize, file: usize, name: &str, value: &'a syn::Expr) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Boolean)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Boolean {
            let message = format!("`{name}=` takes a `boolean`, and this is a `{}`", self.show(&expr.ty));
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) })
    }

    fn scene3d_number_in_range(
        &mut self,
        component: usize,
        file: usize,
        name: &str,
        value: &'a syn::Expr,
        min: Option<f64>,
        max: Option<f64>,
    ) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Number)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Number {
            let message = format!("`{name}=` takes a `number`, and this is a `{}`", self.show(&expr.ty));
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        if let Some(n) = const_number(&expr) {
            let bad_min = min.is_some_and(|lo| n < lo);
            let bad_max = max.is_some_and(|hi| n > hi);
            if !n.is_finite() || bad_min || bad_max {
                let message = match (min, max) {
                    (Some(lo), Some(hi)) => format!("`{name}=` must be between {lo} and {hi}, got {n}"),
                    (Some(lo), None) => format!("`{name}=` must be at least {lo}, got {n}"),
                    (None, Some(hi)) => format!("`{name}=` must be at most {hi}, got {n}"),
                    (None, None) => format!("`{name}=` must be a finite number"),
                };
                self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
                return None;
            }
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) })
    }

    fn scene3d_environment_attr(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<Scene3dEnvironment> {
        if let syn::ExprKind::Text(text) = &value.kind {
            if let Some(code) = parse_scene3d_environment_word(text) {
                return Some(Scene3dEnvironment::Fixed(code));
            }
            let message = "`environment=` takes `\"studio\"`, `\"warm\"`, `\"cool\"`, `\"dark\"`, `\"sunset\"`, or `\"neon\"`".to_owned();
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Text)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Text {
            let message = format!(
                "`environment=` takes a `string` (`\"studio\"`, `\"warm\"`, `\"cool\"`, `\"dark\"`, `\"sunset\"`, or `\"neon\"`), and this is a `{}`",
                self.show(&expr.ty)
            );
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        if let out::ExprKind::Text(text) = &expr.kind {
            if let Some(code) = parse_scene3d_environment_word(text) {
                return Some(Scene3dEnvironment::Fixed(code));
            }
            let message = "`environment=` takes `\"studio\"`, `\"warm\"`, `\"cool\"`, `\"dark\"`, `\"sunset\"`, or `\"neon\"`".to_owned();
            self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
            return None;
        }
        Some(Scene3dEnvironment::Bound(expr))
    }

    fn parse_scene3d_tone_mapping(&mut self, file: usize, value: &'a syn::Expr) -> Option<u32> {
        if let syn::ExprKind::Text(text) = &value.kind {
            match text.trim().to_ascii_lowercase().as_str() {
                "agx" => return Some(0),
                "aces" => return Some(1),
                "linear" => return Some(2),
                _ => {}
            }
        }
        let message = "`tone-mapping=` takes `\"agx\"`, `\"aces\"`, or `\"linear\"`".to_owned();
        self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
        None
    }

    fn parse_scene3d_shadow(&mut self, file: usize, value: &'a syn::Expr) -> Option<u32> {
        if let syn::ExprKind::Text(text) = &value.kind {
            match text.trim().to_ascii_lowercase().as_str() {
                "none" => return Some(0),
                "contact" => return Some(1),
                "directional" => return Some(2),
                _ => {}
            }
        }
        let message = "`shadow=` takes `\"none\"`, `\"contact\"`, or `\"directional\"`".to_owned();
        self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
        None
    }

    fn parse_scene3d_reduce_motion(&mut self, file: usize, value: &'a syn::Expr) -> Option<u32> {
        if let syn::ExprKind::Text(text) = &value.kind {
            match text.trim().to_ascii_lowercase().as_str() {
                "notify" => return Some(0),
                "pause" => return Some(1),
                _ => {}
            }
        }
        let message = "`reduce-motion=` takes `\"notify\"` or `\"pause\"`".to_owned();
        self.refuse(file, value.span, ids::SCENE3D_INPUT_VALUE, message, ids::SCENE3D_INPUT_VALUE.remedy());
        None
    }

    /// Resolves and analyzes a `.wgsl` shader path for `shader`, `shader-effect`,
    /// or `shader-paint`.
    fn shader_file(&mut self, file: usize, tag: &str, written: &'a syn::Expr) -> Option<ShaderLoaded> {
        let syn::ExprKind::Text(path) = &written.kind else {
            let what = match &written.kind {
                syn::ExprKind::Template(_) => "a template, worked out as the view runs",
                _ => "a value",
            };
            let message = format!("a `{tag}` names its shader in quoted text, and this is {what}");
            self.refuse(file, written.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            return None;
        };
        let Some(&shader_file) = self.shader_files.get(path.as_str()) else {
            let rows = self.assets;
            self.meter.charge(path.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
            let found = rows.partition_point(|row| row.path < path.as_str());
            if let Some(row) = rows.get(found).filter(|row| row.path == path.as_str()) {
                if row.kind != crate::AssetKind::Shader {
                    let message = format!("`{path}` is not a `.wgsl` shader file");
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                let message = format!("`{path}` was handed in only as an asset header, not as WGSL source text");
                self.refuse(file, written.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
                return None;
            }
            let said = format!("no `.wgsl` shader of the folder is `{path}`");
            let pick = self.pick(path, |visit| {
                for info in self.files.iter() { // unmetered: each charged by the visit
                    if info.shader {
                        visit(info.path, What::Word("a shader of the folder"));
                    }
                }
            });
            let fix = ids::ASSET_MISSING.remedy();
            match pick {
                Pick::One(name, _) => {
                    let write = words::quoted(name).map(|text| Edit { at: written.span, text });
                    let message = format!("{said}; `{name}` is a shader in the folder");
                    self.raise(Raised { write, ..Raised::new(file, written.span, ids::ASSET_MISSING, message, fix) });
                }
                Pick::Many(one, two, count) => {
                    let message = match count.saturating_sub(2) {
                        0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                    };
                    self.refuse(file, written.span, ids::ASSET_MISSING, message, fix);
                }
                Pick::Nothing => self.refuse(file, written.span, ids::ASSET_MISSING, said, fix),
            }
            return None;
        };
        let Some(info) = self.files.get(shader_file) else { return None };
        if info.unread {
            return None;
        }
        let shader_bytes = u64::try_from(info.text.len()).unwrap_or(u64::MAX);
        let counted = self.shown_paths.contains(path.as_str());
        let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(shader_bytes) };
        let over = if shader_bytes > MAX_ASSET_BYTES {
            Some(format!("`{path}` holds {shader_bytes} bytes, and a file is at most {MAX_ASSET_MB} MB"))
        } else if together > MAX_ASSETS_BYTES {
            Some(format!("with `{path}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB"))
        } else {
            None
        };
        if let Some(message) = over {
            self.refuse(file, written.span, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
            return None;
        }
        if !counted {
            self.shown_paths.insert(path.clone());
            self.shown_bytes = together;
        }
        let analysis = self.analyze_wgsl(shader_file)?;
        Some(ShaderLoaded { path: path.clone(), analysis })
    }

    /// Analyzes a `.wgsl` hook file once, reporting any WGSL contract problems
    /// on the `.wgsl` file's span and caching the result by file index.
    fn analyze_wgsl(&mut self, shader_file: usize) -> Option<Rc<crate::wgsl::WgslAnalysis>> {
        if let Some(cached) = self.analyzed_shaders.get(&shader_file) {
            return cached.as_ref().map(Rc::clone);
        }
        let text = self.files.get(shader_file).map(|info| info.text)?;
        let analysis = crate::wgsl::read(text, self.meter);
        if self.meter.out() {
            return None;
        }
        for problem in self.meter.each(&analysis.problems) {
            match problem {
                crate::wgsl::WgslProblem::UnsupportedFieldType { span, name, found } => {
                    let message = format!(
                        "shader input `{name}` uses unsupported type `{found}` (supported: `f32`, `vec2<f32>`, `vec3<f32>`, `vec4<f32>`, `u32`, `i32`, or `u32` with `/// bool`)"
                    );
                    self.refuse(shader_file, *span, ids::CANVAS_SCRIPT_KIND, message, ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::wgsl::WgslProblem::DuplicateInput { span, name, first } => {
                    let message = format!("shader input `{name}` is declared twice in `struct Inputs`");
                    let mut raised = Raised::new(shader_file, *span, ids::CANVAS_INPUT_NAME, message, ids::CANVAS_INPUT_NAME.remedy());
                    raised.also.push(Seen { file: shader_file, at: *first, note: format!("first declared `{name}` here") });
                    self.raise(raised);
                }
                crate::wgsl::WgslProblem::ReservedFieldName { span, name } => {
                    let message = format!("shader input `{name}` shares a name with a built-in shader attribute");
                    self.refuse(shader_file, *span, ids::CANVAS_INPUT_NAME, message, ids::CANVAS_INPUT_NAME.remedy());
                }
                crate::wgsl::WgslProblem::BadAnnotation { span, detail }
                | crate::wgsl::WgslProblem::DefaultOutOfRange { span, detail, .. } => {
                    self.refuse(shader_file, *span, ids::CANVAS_SCRIPT_KIND, detail.clone(), ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::wgsl::WgslProblem::ColorOnNonVec4 { span, name, found } => {
                    let message = format!("`/// color` on `{name}` requires `vec4<f32>`, found `{found}`");
                    self.refuse(shader_file, *span, ids::CANVAS_SCRIPT_KIND, message, ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::wgsl::WgslProblem::ReservedStructRedeclared { span, name } => {
                    let message = format!("`{name}` is provided by Nuxie's engine prelude and must not be redeclared");
                    self.refuse(shader_file, *span, ids::CANVAS_SCRIPT_KIND, message, ids::CANVAS_SCRIPT_KIND.remedy());
                }
                crate::wgsl::WgslProblem::NonPremultipliedAlpha { span, fn_name, snippet } => {
                    let message = format!(
                        "`{fn_name}` returns non-premultiplied alpha (`{snippet}`); multiply RGB by alpha: `vec4<f32>(rgb * a, a)`"
                    );
                    self.refuse(
                        shader_file,
                        *span,
                        ids::SHADER_NON_PREMULTIPLIED_ALPHA,
                        message,
                        ids::SHADER_NON_PREMULTIPLIED_ALPHA.remedy(),
                    );
                }
            }
        }
        if self.meter.out() {
            return None;
        }
        let shared = Rc::new(analysis);
        self.analyzed_shaders.insert(shader_file, Some(Rc::clone(&shared)));
        Some(shared)
    }

    fn lookup_shader_input(&self, loaded: &ShaderLoaded, name: &str) -> Option<MatchedShaderInput> {
        if let Some(field) = loaded.analysis.input_by_name(name) {
            return Some(MatchedShaderInput::Uniform(field.clone()));
        }
        for tex in self.meter.each(&loaded.analysis.textures) {
            if tex.name == name {
                return Some(MatchedShaderInput::Texture(tex.name.clone()));
            }
        }
        None
    }

    fn check_shader_input(
        &mut self,
        component: usize,
        file: usize,
        tag: &str,
        attr_name: &syn::Name,
        attr_span: Span,
        matched: &MatchedShaderInput,
        value: &'a syn::Expr,
    ) -> Option<ShaderInput> {
        let binding_key = format!("${tag}:input:{}", attr_name.text);
        match matched {
            MatchedShaderInput::Texture(tex_name) => {
                if let syn::ExprKind::Text(path) = &value.kind {
                    let row = self.asset_row(file, value.span, path)?;
                    return match row.kind {
                        crate::AssetKind::Picture { width, height } => {
                            let (path, width, height) = self.check_picture_limits(file, value.span, row.path, width, height, row.bytes)?;
                            Some(ShaderInput {
                                span: attr_span,
                                name: attr_name.clone(),
                                binding_key,
                                kind: ShaderInputKind::Image,
                                value: ShaderInputValue::Image(Picture { path, width, height, fit: ImageFit::Fill }),
                            })
                        }
                        crate::AssetKind::Video { width, height } => {
                            let (path, width, height) = self.check_video_limits(file, value.span, row.path, width, height, row.bytes)?;
                            Some(ShaderInput {
                                span: attr_span,
                                name: attr_name.clone(),
                                binding_key,
                                kind: ShaderInputKind::Video,
                                value: ShaderInputValue::Video(VideoAsset { path, width, height }),
                            })
                        }
                        _ => {
                            let message = format!("`{path}` is not a picture or video file for texture input `{tex_name}`");
                            self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                            None
                        }
                    };
                }
                if !matches!(&value.kind, syn::ExprKind::Template(_)) {
                    let before = self.refusals.len();
                    let mut cx = self.cx(Site::Component(component));
                    let mut checked = self.expr(&mut cx, value, None);
                    if self.refusals.len() == before {
                        self.canonicalize_pkg_asset_expr(file, &mut checked);
                        if self.is_media_picture_shape(&checked.ty) {
                            let label = self.written_at(file, value.span).unwrap_or("still");
                            let message = format!(
                                "`{tex_name}` takes a picture or video path in quotes or a media address for this `{tag}` texture binding. `{label}` is a `Picture`: write `{tex_name}={label}.address`.",
                            );
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                            return None;
                        }
                        if self.is_media_video_shape(&checked.ty) {
                            let label = self.written_at(file, value.span).unwrap_or("clip");
                            let message = format!(
                                "`{tex_name}` takes a picture or video path in quotes or a media address for this `{tag}` texture binding. `{label}` is a `Video`: write `{tex_name}={label}.address`.",
                            );
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                            return None;
                        }
                        if self.is_media_model3d_shape(&checked.ty) {
                            let label = self.written_at(file, value.span).unwrap_or("mesh");
                            let message = format!(
                                "`{label}` is a `Model3D`, and `{tex_name}` takes a picture or video for this `{tag}` texture binding",
                            );
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                            return None;
                        }
                        if self.is_media_audio_shape(&checked.ty) {
                            let label = self.written_at(file, value.span).unwrap_or("clip");
                            let message = format!(
                                "`{label}` is an `Audio`, and `{tex_name}` takes a picture or video for this `{tag}` texture binding",
                            );
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                            return None;
                        }
                        if let Some((candidates, dynamic_needed)) = self.resolve_shader_media_images(component, &checked) {
                            self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Image);
                            let mut resolved: Vec<Picture> = Vec::new();
                            for (candidate, in_prod) in self.meter.each(candidates) {
                                let (path, width, height) = match candidate {
                                    super::media::ResolvedPictureCandidate::MediaStep(step_idx) => {
                                        let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                            return None;
                                        };
                                        if in_prod && step.chosen.is_some() {
                                            self.check_picture_limits(file, value.span, &step.address, step.width, step.height, step.bytes)?
                                        } else {
                                            (step.address, step.width, step.height)
                                        }
                                    }
                                    super::media::ResolvedPictureCandidate::VideoPosterStep(step_idx) => {
                                        let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                            return None;
                                        };
                                        let poster_path = step.poster?;
                                        if in_prod && step.chosen.is_some() && step.poster_bytes > 0 {
                                            self.check_picture_limits(
                                                file,
                                                value.span,
                                                &poster_path,
                                                step.poster_width,
                                                step.poster_height,
                                                step.poster_bytes,
                                            )?
                                        } else {
                                            (poster_path, step.poster_width, step.poster_height)
                                        }
                                    }
                                    super::media::ResolvedPictureCandidate::FolderAsset { path, width, height, bytes } => {
                                        if in_prod {
                                            self.check_picture_limits(file, value.span, &path, width, height, bytes)?
                                        } else {
                                            (path, width, height)
                                        }
                                    }
                                };
                                resolved.push(Picture { path, width, height, fit: ImageFit::Fill });
                            }
                            return match resolved.len() {
                                0 => None,
                                1 if !dynamic_needed => resolved.pop().map(|picture| ShaderInput {
                                    span: attr_span,
                                    name: attr_name.clone(),
                                    binding_key,
                                    kind: ShaderInputKind::Image,
                                    value: ShaderInputValue::Image(picture),
                                }),
                                _ => Some(ShaderInput {
                                    span: attr_span,
                                    name: attr_name.clone(),
                                    binding_key,
                                    kind: ShaderInputKind::Image,
                                    value: ShaderInputValue::ImageChoices(checked, resolved),
                                }),
                            };
                        }
                        if let Some((candidates, dynamic_needed)) = self.resolve_shader_media_videos(component, &checked) {
                            self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Video);
                            let mut resolved: Vec<VideoAsset> = Vec::new();
                            for (candidate, in_prod) in self.meter.each(candidates) {
                                let (path, width, height) = match candidate {
                                    super::media::ResolvedVideoCandidate::MediaStep(step_idx) => {
                                        let Some(step) = self.media_steps.get(step_idx).cloned() else {
                                            return None;
                                        };
                                        if in_prod && step.chosen.is_some() {
                                            self.check_video_limits(file, value.span, &step.address, step.width, step.height, step.bytes)?
                                        } else {
                                            (step.address, step.width, step.height)
                                        }
                                    }
                                    super::media::ResolvedVideoCandidate::FolderAsset { path, width, height, bytes } => {
                                        if in_prod {
                                            self.check_video_limits(file, value.span, &path, width, height, bytes)?
                                        } else {
                                            (path, width, height)
                                        }
                                    }
                                };
                                resolved.push(VideoAsset { path, width, height });
                            }
                            return match resolved.len() {
                                0 => None,
                                1 if !dynamic_needed => resolved.pop().map(|video| ShaderInput {
                                    span: attr_span,
                                    name: attr_name.clone(),
                                    binding_key,
                                    kind: ShaderInputKind::Video,
                                    value: ShaderInputValue::Video(video),
                                }),
                                _ => Some(ShaderInput {
                                    span: attr_span,
                                    name: attr_name.clone(),
                                    binding_key,
                                    kind: ShaderInputKind::Video,
                                    value: ShaderInputValue::VideoChoices(checked, resolved),
                                }),
                            };
                        }
                        if self.resolve_media_model3d(component, &checked).is_some() {
                            let message = format!(
                                "`{tex_name}` takes a picture or video for this `{tag}` texture binding, not a 3D model",
                            );
                            self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                            return None;
                        }
                        if self.audio_candidate_in_expr(component, &checked).is_some() {
                            let message = format!(
                                "`{tex_name}` takes a picture or video for this `{tag}` texture binding, not an audio clip",
                            );
                            self.refuse(file, value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                            return None;
                        }
                    } else {
                        self.refusals.truncate(before);
                    }
                }
                let message = format!("`{tex_name}` takes a quoted picture or video path or a publish-time `nuxie/media` address for this `{tag}` texture binding");
                self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                None
            }
            MatchedShaderInput::Uniform(field) => match field.kind {
                crate::wgsl::WgslInputKind::Color => {
                    let shown = self.look_value(file, Within::Tag(component), words::COLOR_PROPERTY, words::Takes::Color, value)?;
                    Some(ShaderInput {
                        span: attr_span,
                        name: attr_name.clone(),
                        binding_key,
                        kind: ShaderInputKind::Color,
                        value: ShaderInputValue::Value(shown),
                    })
                }
                crate::wgsl::WgslInputKind::F32
                | crate::wgsl::WgslInputKind::U32
                | crate::wgsl::WgslInputKind::I32 => {
                    let mut cx = self.cx(Site::Component(component));
                    let before = self.refusals.len();
                    let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Number)));
                    if self.refusals.len() > before || is_poison(&expr.ty) {
                        return None;
                    }
                    if expr.ty != Ty::Number {
                        let message = format!("`{}` takes a `number`, and this is a `{}`", field.name, self.show(&expr.ty));
                        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                        return None;
                    }
                    if let Some(n) = const_number(&expr) {
                        if field.kind == crate::wgsl::WgslInputKind::U32
                            && (!n.is_finite() || n < 0.0 || n > f64::from(u32::MAX))
                        {
                            let message = format!("`{}` is a `u32` input (`0..{}`), and `{n}` is outside that range", field.name, u32::MAX);
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                            return None;
                        }
                        if field.kind == crate::wgsl::WgslInputKind::I32
                            && (!n.is_finite() || n < f64::from(i32::MIN) || n > f64::from(i32::MAX))
                        {
                            let message = format!("`{}` is an `i32` input (`{}..{}`), and `{n}` is outside that range", field.name, i32::MIN, i32::MAX);
                            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                            return None;
                        }
                        if let Some((lo, hi)) = field.range {
                            let outside = match field.kind {
                                crate::wgsl::WgslInputKind::F32 => {
                                    let n32 = n as f32;
                                    !n.is_finite() || !n32.is_finite() || n32 < lo || n32 > hi
                                }
                                _ => !n.is_finite() || n < f64::from(lo) || n > f64::from(hi),
                            };
                            if outside {
                                let message = format!("`{}` takes a number in `{lo}..{hi}`, and `{n}` is outside that range", field.name);
                                self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                                return None;
                            }
                        }
                    }
                    let bound = self.not_written_out(&expr).is_some();
                    let kind = match field.kind {
                        crate::wgsl::WgslInputKind::F32 => ShaderInputKind::Float,
                        crate::wgsl::WgslInputKind::U32 => ShaderInputKind::Uint,
                        _ => ShaderInputKind::Int,
                    };
                    Some(ShaderInput {
                        span: attr_span,
                        name: attr_name.clone(),
                        binding_key,
                        kind,
                        value: ShaderInputValue::Value(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) }),
                    })
                }
                crate::wgsl::WgslInputKind::Bool => {
                    let shown = self.checked_bool_attr(component, file, &field.name, value)?;
                    Some(ShaderInput {
                        span: attr_span,
                        name: attr_name.clone(),
                        binding_key,
                        kind: ShaderInputKind::Bool,
                        value: ShaderInputValue::Value(shown),
                    })
                }
                crate::wgsl::WgslInputKind::Vec2
                | crate::wgsl::WgslInputKind::Vec3
                | crate::wgsl::WgslInputKind::Vec4 => {
                    let count = field.kind.component_count();
                    let vals = self.parse_shader_vec(file, &field.name, count, value)?;
                    let kind = match field.kind {
                        crate::wgsl::WgslInputKind::Vec2 => ShaderInputKind::Vec2,
                        crate::wgsl::WgslInputKind::Vec3 => ShaderInputKind::Vec3,
                        _ => ShaderInputKind::Vec4,
                    };
                    Some(ShaderInput {
                        span: attr_span,
                        name: attr_name.clone(),
                        binding_key,
                        kind,
                        value: ShaderInputValue::Vec(vals),
                    })
                }
            },
        }
    }

    fn parse_shader_vec(&mut self, file: usize, name: &str, count: usize, value: &'a syn::Expr) -> Option<Vec<f32>> {
        if let syn::ExprKind::Text(text) = &value.kind {
            let mut out = Vec::new();
            for part in self.meter.each(text.split(|c: char| c == ',' || c.is_ascii_whitespace())) {
                if part.is_empty() {
                    continue;
                }
                let Ok(v) = part.parse::<f32>() else {
                    let message = format!("`{name}` takes {count} numbers (as `\"0.5, 1.0\"`), and `{part}` is not a number");
                    self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                    return None;
                };
                if !v.is_finite() {
                    let message = format!("`{name}` takes finite numbers");
                    self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
                    return None;
                }
                out.push(v);
            }
            if out.len() == count {
                return Some(out);
            }
            let message = format!("`{name}` takes {count} numbers, found {}", out.len());
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
            return None;
        }
        let message = format!("`{name}` takes {count} comma-separated numbers in quotes, e.g. `{name}=\"0.5, 1.0\"`");
        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
        None
    }

    fn shader_unknown_input(&mut self, file: usize, tag: &str, loaded: &ShaderLoaded, attribute: &syn::Name) {
        let name = attribute.text.as_str();
        let inputs = &loaded.analysis.inputs;
        let textures = &loaded.analysis.textures;
        if inputs.is_empty() && textures.is_empty() {
            let message = format!("`{}` declares no inputs, so `{tag}` takes no attribute `{name}`", loaded.path);
            self.refuse(file, attribute.span, ids::CANVAS_UNKNOWN_INPUT, message, ids::CANVAS_UNKNOWN_INPUT.remedy());
            return;
        }
        let pick = self.pick(name, |visit| {
            for input in inputs { // unmetered: each charged by the visit
                visit(input.name.as_str(), What::Word("an input of this shader"));
            }
            for tex in textures { // unmetered: each charged by the visit
                visit(tex.name.as_str(), What::Word("a texture of this shader"));
            }
        });
        let (message, write) = match pick {
            Pick::One(suggested, _) => (
                format!("`{}` declares no input `{name}`; it declares `{suggested}`", loaded.path),
                Some(Edit { at: attribute.span, text: suggested.to_owned() }),
            ),
            Pick::Many(_, _, _) | Pick::Nothing => (
                format!("`{}` declares no input `{name}`", loaded.path),
                None,
            ),
        };
        self.raise(Raised { write, ..Raised::new(file, attribute.span, ids::CANVAS_UNKNOWN_INPUT, message, ids::CANVAS_UNKNOWN_INPUT.remedy()) });
    }

    fn check_shader_effect(&mut self, component: usize, file: usize, element: &'a syn::Element, named: &mut Named<'a>) {
        let tag = crate::library::SHADER_EFFECT;
        let Some(written) = &element.content else {
            let message = format!("this `{tag}` names no shader: write a quoted `.wgsl` path after `{tag}`");
            self.refuse(file, element.tag.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            return;
        };
        if let Some(first) = element.children.first() {
            let message = format!("this `{tag}` holds `{}` beneath it, and a `{tag}` holds nothing", node_word(first).1);
            self.refuse(file, element.tag.span, ids::CANVAS_CHILDREN, message, ids::CANVAS_CHILDREN.remedy());
        }
        let Some(loaded) = self.shader_file(file, tag, written) else { return };
        let mut id: Option<syn::Text> = None;
        let mut target: Option<&'a syn::Expr> = None;
        let mut enabled: Option<Shown> = None;
        let mut max_sample_offset: Option<Shown> = None;
        let mut paused: Option<Shown> = None;
        let mut geometry_explicit: Option<ShaderGeometry> = None;
        let mut cols_override: Option<(u32, syn::Span)> = None;
        let mut rows_override: Option<(u32, syn::Span)> = None;
        let mut time_scale: Option<Shown> = None;
        let mut resolution_scale: Option<Shown> = None;
        let mut inputs = Vec::new();
        for attribute in self.meter.each(&element.attributes) {
            let name = attribute.name.text.as_str();
            if name == words::ID {
                id = self.element_id(file, &attribute.value, named);
            } else if name == words::SHADER_TARGET {
                target = Some(&attribute.value);
            } else if name == words::SHADER_ENABLED {
                enabled = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if name == words::SHADER_PAD || name == words::SHADER_MAX_SAMPLE_OFFSET {
                max_sample_offset = self.checked_number_attr(component, file, name, &attribute.value);
            } else if name == words::SHADER_GEOMETRY {
                if let Some(geom) = self.parse_shader_geometry(file, &attribute.value, false) {
                    geometry_explicit = Some(geom);
                }
            } else if name == words::SHADER_COLUMNS {
                if let Some(cols) = self.fixed_u32_in_range(file, name, &attribute.value, 1, 128) {
                    cols_override = Some((cols, attribute.span));
                }
            } else if name == words::SHADER_ROWS {
                if let Some(rows) = self.fixed_u32_in_range(file, name, &attribute.value, 1, 128) {
                    rows_override = Some((rows, attribute.span));
                }
            } else if name == words::PAUSED {
                paused = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if name == words::SHADER_TIME_SCALE {
                time_scale = self.checked_number_attr(component, file, name, &attribute.value);
            } else if name == words::SHADER_RESOLUTION_SCALE {
                resolution_scale = self.checked_number_attr(component, file, name, &attribute.value);
            } else if let Some(matched) = self.lookup_shader_input(&loaded, name) {
                if let Some(input) = self.check_shader_input(component, file, tag, &attribute.name, attribute.span, &matched, &attribute.value) {
                    inputs.push(input);
                }
            } else {
                self.shader_unknown_input(file, tag, &loaded, &attribute.name);
            }
        }
        let mut geometry = match geometry_explicit {
            Some(g) => g,
            None if cols_override.is_some() || rows_override.is_some() => {
                ShaderGeometry::Grid { columns: 16, rows: 16 }
            }
            None => ShaderGeometry::Quad,
        };
        if let Some((cols, span)) = cols_override {
            match &mut geometry {
                ShaderGeometry::Grid { columns, .. } => *columns = cols,
                _ => self.refuse(
                    file,
                    span,
                    ids::TAG_VALUE,
                    "`columns=` requires `geometry=\"grid\"`".to_owned(),
                    ids::TAG_VALUE.remedy(),
                ),
            }
        }
        if let Some((rows, span)) = rows_override {
            match &mut geometry {
                ShaderGeometry::Grid { rows: r, .. } => *r = rows,
                _ => self.refuse(
                    file,
                    span,
                    ids::TAG_VALUE,
                    "`rows=` requires `geometry=\"grid\"`".to_owned(),
                    ids::TAG_VALUE.remedy(),
                ),
            }
        }
        let effect = ShaderEffect {
            span: element.span,
            id,
            path: loaded.path,
            enabled,
            max_sample_offset,
            geometry,
            paused,
            time_scale,
            resolution_scale,
            inputs,
        };
        if let Some(target_expr) = target {
            if self.in_conditional_branch > 0 {
                let message = format!("a `{tag}` with `{}=` cannot be placed conditionally inside `if` or `match`; bind `{}=` instead", words::SHADER_TARGET, words::SHADER_ENABLED);
                self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                return;
            }
            self.placed_shader_effects.push(super::tags::PlacedShaderEffect { component, named: target_expr, effect });
        } else if self.view_holder.is_some() {
            if self.in_conditional_branch > self.holder_branch_depth {
                let message = format!("a `{tag}` cannot be placed conditionally inside `if` or `match`; attach it directly to the element and bind `{}=` instead", words::SHADER_ENABLED);
                self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                return;
            }
            if !self.child_shader_effects.is_empty() {
                let message = format!("an element takes at most one `{tag}`");
                self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
            } else {
                self.child_shader_effects.push(effect);
            }
        } else {
            let message = format!("a `{tag}` at the top of a view must name an element with `{}=\"id\"`, or be nested inside an element", words::SHADER_TARGET);
            self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
        }
    }

    fn check_shader_paint(&mut self, component: usize, file: usize, element: &'a syn::Element, named: &mut Named<'a>) {
        let tag = crate::library::SHADER_PAINT;
        let Some(written) = &element.content else {
            let message = format!("this `{tag}` names no shader: write a quoted `.wgsl` path after `{tag}`");
            self.refuse(file, element.tag.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
            return;
        };
        if let Some(first) = element.children.first() {
            let message = format!("this `{tag}` holds `{}` beneath it, and a `{tag}` holds nothing", node_word(first).1);
            self.refuse(file, element.tag.span, ids::CANVAS_CHILDREN, message, ids::CANVAS_CHILDREN.remedy());
        }
        let Some(loaded) = self.shader_file(file, tag, written) else { return };
        if !loaded.analysis.has_paint_fn {
            let message = format!("`{}` declares no `fn paint(p: NuxPaint) -> vec4<f32>`, which `{tag}` requires", loaded.path);
            self.refuse(file, written.span, ids::CANVAS_SCRIPT_KIND, message, ids::CANVAS_SCRIPT_KIND.remedy());
        }
        let mut id: Option<syn::Text> = None;
        let mut target: Option<&'a syn::Expr> = None;
        let mut opacity: Option<Shown> = None;
        let mut paused: Option<Shown> = None;
        let mut time_scale: Option<Shown> = None;
        let mut inputs = Vec::new();
        for attribute in self.meter.each(&element.attributes) {
            let name = attribute.name.text.as_str();
            if name == words::ID {
                id = self.element_id(file, &attribute.value, named);
            } else if name == words::SHADER_TARGET {
                target = Some(&attribute.value);
            } else if name == "opacity" {
                opacity = self.checked_number_attr(component, file, name, &attribute.value);
            } else if name == words::PAUSED {
                paused = self.checked_bool_attr(component, file, name, &attribute.value);
            } else if name == words::SHADER_TIME_SCALE {
                time_scale = self.checked_number_attr(component, file, name, &attribute.value);
            } else if let Some(matched) = self.lookup_shader_input(&loaded, name) {
                if let Some(input) = self.check_shader_input(component, file, tag, &attribute.name, attribute.span, &matched, &attribute.value) {
                    inputs.push(input);
                }
            } else {
                self.shader_unknown_input(file, tag, &loaded, &attribute.name);
            }
        }
        let paint = ShaderPaint {
            span: element.span,
            id,
            path: loaded.path,
            uses_stroke_uv: loaded.analysis.references_stroke_uv,
            opacity,
            paused,
            time_scale,
            inputs,
        };
        if let Some(target_expr) = target {
            if self.in_conditional_branch > 0 {
                let message = format!("a `{tag}` with `{}=` cannot be placed conditionally inside `if` or `match`; bind `opacity=` instead", words::SHADER_TARGET);
                self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                return;
            }
            self.placed_shader_paints.push(super::tags::PlacedShaderPaint { component, named: target_expr, paint });
        } else if self.view_holder.is_some() {
            if self.in_conditional_branch > self.holder_branch_depth {
                let message = format!("a `{tag}` cannot be placed conditionally inside `if` or `match`; attach it directly to the element and bind `opacity=` instead");
                self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
                return;
            }
            if self.child_shader_paint.is_some() {
                let message = format!("an element takes at most one `{tag}`");
                self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
            } else {
                self.child_shader_paint = Some(paint);
            }
        } else {
            let message = format!("a `{tag}` at the top of a view must name an element with `{}=\"id\"`, or be nested inside an element", words::SHADER_TARGET);
            self.refuse(file, element.tag.span, ids::TAG_VALUE, message, ids::TAG_VALUE.remedy());
        }
    }

    /// Resolves a `model3d` element's model: the explicit empty placeholder
    /// (`model3d ""`), or the one `.glb` its words name ([`Self::model3d_file`]).
    fn model3d_source(&mut self, file: usize, component: usize, written: &'a syn::Expr) -> Option<Model3dSource> {
        if matches!(&written.kind, syn::ExprKind::Text(path) if path.is_empty()) {
            return Some(Model3dSource::Empty);
        }
        self.model3d_file(file, component, written).map(Model3dSource::One)
    }

    fn model3d_file(&mut self, file: usize, component: usize, written: &'a syn::Expr) -> Option<String> {
        if let syn::ExprKind::Text(path) = &written.kind {
            let row = self.asset_row(file, written.span, path)?;
            if row.kind != crate::AssetKind::Model3d {
                let message = format!("`{path}` is not a binary glTF (`.glb`) 3D model");
                self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                return None;
            }
            if !self.count_shown_asset_bytes(file, written.span, row.path, row.bytes) {
                return None;
            }
            return Some(row.path.to_owned());
        }
        if !matches!(&written.kind, syn::ExprKind::Template(_)) {
            let before = self.refusals.len();
            let mut cx = self.cx(Site::Component(component));
            let checked = self.expr(&mut cx, written, None);
            if self.refusals.len() == before {
                if self.is_media_model3d_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("mesh");
                    let message = format!(
                        "a `{}` names its `.glb` model in quoted text or a media model3d address. `{label}` is a `Model3D`: write `{} {label}.address`.",
                        crate::library::MODEL3D,
                        crate::library::MODEL3D,
                    );
                    self.refuse(file, written.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
                    return None;
                }
                if self.is_media_audio_shape(&checked.ty) {
                    let label = self.written_at(file, written.span).unwrap_or("clip");
                    let message = format!("`{label}` is an `Audio`, and a `{}` shows a 3D model", crate::library::MODEL3D);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
                if let Some(candidates) = self.resolve_media_model3d(component, &checked) {
                    self.record_view_media_expr(component, &checked, super::media::ViewMediaAccept::Model3d);
                    let mut resolved: Vec<String> = Vec::new();
                    for candidate in self.meter.each(candidates) {
                        let path = match candidate {
                            super::media::ResolvedModel3dCandidate::MediaStep(step_idx) => {
                                let Some((address, is_chosen, bytes)) = self
                                    .media_steps
                                    .get(step_idx)
                                    .and_then(|step| {
                                        self.meter
                                            .charge(step.address.len().max(1))
                                            .then(|| (step.address.clone(), step.chosen.is_some(), step.bytes))
                                    })
                                else {
                                    return None;
                                };
                                if is_chosen
                                    && !self.count_shown_asset_bytes(file, written.span, &address, bytes)
                                {
                                    return None;
                                }
                                address
                            }
                            super::media::ResolvedModel3dCandidate::FolderAsset { path, bytes } => {
                                if !self.count_shown_asset_bytes(file, written.span, &path, bytes) {
                                    return None;
                                }
                                path
                            }
                        };
                        resolved.push(path);
                    }
                    if resolved.len() == 1 {
                        return resolved.pop();
                    }
                    if resolved.len() > 1 {
                        let message = format!(
                            "a `{}` takes a single fixed `.glb` model path, and this media expression resolves to {} 3D models",
                            crate::library::MODEL3D,
                            resolved.len(),
                        );
                        self.refuse(file, written.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
                        return None;
                    }
                }
                if let Some(audio_path) = self.audio_candidate_in_expr(component, &checked) {
                    let message = format!("`{audio_path}` is an audio clip, and a `{}` shows a 3D model", crate::library::MODEL3D);
                    self.refuse(file, written.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
                    return None;
                }
            } else {
                self.refusals.truncate(before);
            }
        }
        let what = match &written.kind {
            syn::ExprKind::Template(_) => "a template, worked out as the view runs",
            _ => "a value",
        };
        let message = format!("a `{}` names its `.glb` model in quoted text, and this is {what}", crate::library::MODEL3D);
        self.refuse(file, written.span, ids::CANVAS_SOURCE, message, ids::CANVAS_SOURCE.remedy());
        None
    }

    fn parse_shader_geometry(&mut self, file: usize, value: &'a syn::Expr, allow_custom: bool) -> Option<ShaderGeometry> {
        let syn::ExprKind::Text(text) = &value.kind else {
            let message = "`geometry=` takes quoted text such as `\"quad\"` or `\"grid(32, 32)\"`".to_owned();
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
            return None;
        };
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("quad") {
            return Some(ShaderGeometry::Quad);
        }
        if trimmed.eq_ignore_ascii_case("grid") {
            return Some(ShaderGeometry::Grid { columns: 16, rows: 16 });
        }
        if let Some(inner) = trimmed
            .strip_prefix("grid(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let mut parts = inner.split(',');
            let c_str = parts.next().map(str::trim).unwrap_or("");
            let r_str = parts.next().map(str::trim).unwrap_or("");
            if parts.next().is_none()
                && let (Ok(c), Ok(r)) = (c_str.parse::<u32>(), r_str.parse::<u32>())
                && (1..=128).contains(&c)
                && (1..=128).contains(&r)
            {
                return Some(ShaderGeometry::Grid { columns: c, rows: r });
            }
            let message = format!("`geometry=\"{text}\"` must use grid counts between 1 and 128, e.g. `\"grid(32, 32)\"`");
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
            return None;
        }
        if allow_custom && trimmed.eq_ignore_ascii_case("custom") {
            return Some(ShaderGeometry::Custom { vertices: 3, instances: 1 });
        }
        let message = if allow_custom {
            format!("`geometry=\"{text}\"` is not valid; use `\"quad\"`, `\"grid(cols, rows)\"`, or `\"custom\"`")
        } else {
            format!("`geometry=\"{text}\"` is not valid; use `\"quad\"` or `\"grid(cols, rows)\"`")
        };
        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
        None
    }

    fn parse_model3d_environment(&mut self, file: usize, value: &'a syn::Expr) -> Option<u32> {
        if let syn::ExprKind::Text(text) = &value.kind {
            match text.trim().to_ascii_lowercase().as_str() {
                "studio" | "default" => return Some(0),
                "warm" => return Some(1),
                "cool" => return Some(2),
                "dark" | "night" => return Some(3),
                "sunset" => return Some(4),
                "neon" => return Some(5),
                _ => {}
            }
        }
        let message = "`environment=` takes `\"studio\"`, `\"warm\"`, `\"cool\"`, `\"dark\"`, `\"sunset\"`, or `\"neon\"`".to_owned();
        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
        None
    }

    fn parse_model3d_tone_mapping(&mut self, file: usize, value: &'a syn::Expr) -> Option<u32> {
        if let syn::ExprKind::Text(text) = &value.kind {
            match text.trim().to_ascii_lowercase().as_str() {
                "agx" => return Some(0),
                "aces" => return Some(1),
                "linear" => return Some(2),
                _ => {}
            }
        }
        let message = "`tone-mapping=` takes `\"agx\"`, `\"aces\"`, or `\"linear\"`".to_owned();
        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
        None
    }

    fn checked_number_attr(&mut self, component: usize, file: usize, name: &str, value: &'a syn::Expr) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Number)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Number {
            let message = format!("`{name}=` takes a `number`, and this is a `{}`", self.show(&expr.ty));
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
            return None;
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) })
    }

    fn checked_bool_attr(&mut self, component: usize, file: usize, name: &str, value: &'a syn::Expr) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Boolean)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Boolean {
            let message = format!("`{name}=` takes a `boolean`, and this is a `{}`", self.show(&expr.ty));
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
            return None;
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) })
    }

    fn checked_text_attr(&mut self, component: usize, file: usize, name: &str, value: &'a syn::Expr) -> Option<Shown> {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Text)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Text {
            let message = format!("`{name}=` takes a `string`, and this is a `{}`", self.show(&expr.ty));
            self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
            return None;
        }
        let bound = self.not_written_out(&expr).is_some();
        Some(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) })
    }

    fn checked_orbit_attr(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<Shown> {
        if let syn::ExprKind::Text(text) = &value.kind {
            if text.eq_ignore_ascii_case("drag") {
                return Some(Shown::Fixed(out::Expr { span: value.span, ty: Ty::Boolean, kind: out::ExprKind::Boolean(true) }));
            }
            if text.eq_ignore_ascii_case("none") {
                return Some(Shown::Fixed(out::Expr { span: value.span, ty: Ty::Boolean, kind: out::ExprKind::Boolean(false) }));
            }
        }
        self.checked_bool_attr(component, file, words::MODEL3D_ORBIT, value)
    }

    fn fixed_bool_attr(&mut self, file: usize, name: &str, value: &'a syn::Expr) -> Option<bool> {
        if let syn::ExprKind::Boolean(flag) = value.kind {
            return Some(flag);
        }
        let message = format!("`{name}=` takes `true` or `false`");
        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
        None
    }

    fn fixed_u32_in_range(&mut self, file: usize, name: &str, value: &'a syn::Expr, min: u32, max: u32) -> Option<u32> {
        if let syn::ExprKind::Number(n) = value.kind
            && n.is_finite()
            && n.fract() == 0.0
            && n >= f64::from(min)
            && n <= f64::from(max)
        {
            return Some(n as u32);
        }
        let message = format!("`{name}=` takes a whole number from {min} to {max}");
        self.refuse(file, value.span, ids::CANVAS_INPUT_VALUE, message, ids::CANVAS_INPUT_VALUE.remedy());
        None
    }

    /// Rewrites package-relative string literals in value-yielding positions of
    /// an asset expression (`image`, `video`, `poster`, canvas/scene3d/shader
    /// textures) inside an external `[lib]` file to their canonical
    /// `@pkg/<package>/<rel_path>` asset keys when that asset exists in
    /// `self.assets`, leaving comparison operands (`if` conditions, `match`
    /// scrutinees) untouched.
    pub(super) fn canonicalize_pkg_asset_expr(&self, file: usize, expr: &mut out::Expr) {
        let Some(pkg) = self
            .files
            .get(file)
            .filter(|info| info.external)
            .and_then(|info| info.package)
        else {
            return;
        };
        self.canonicalize_pkg_asset_expr_inner(pkg, expr, 0);
    }

    fn canonicalize_pkg_asset_expr_inner(&self, pkg: &str, expr: &mut out::Expr, depth: usize) {
        if depth > 64 || !self.meter.charge(1) {
            return;
        }
        let next = depth.saturating_add(1);
        match &mut expr.kind {
            out::ExprKind::Text(text) => {
                if !text.is_empty() && !text.starts_with(crate::library::PACKAGE_ASSET_PREFIX) {
                    let canonical = crate::library::package_asset_path(pkg, text);
                    let rows = self.assets;
                    self.meter.charge(canonical.len().max(1));
                    let found = rows.partition_point(|row| row.path < canonical.as_str());
                    if rows.get(found).is_some_and(|row| row.path == canonical.as_str()) {
                        *text = canonical;
                    }
                }
            }
            out::ExprKind::If { then, otherwise, .. } => {
                self.canonicalize_pkg_asset_expr_inner(pkg, then, next);
                self.canonicalize_pkg_asset_expr_inner(pkg, otherwise, next);
            }
            out::ExprKind::Match { cases, .. } => {
                for case in self.meter.each(cases.iter_mut()) {
                    self.canonicalize_pkg_asset_expr_inner(pkg, &mut case.value, next);
                }
            }
            out::ExprKind::Binary { operator: syn::Operator::Otherwise, left, right } => {
                self.canonicalize_pkg_asset_expr_inner(pkg, left, next);
                self.canonicalize_pkg_asset_expr_inner(pkg, right, next);
            }
            out::ExprKind::Unwrap(inner) | out::ExprKind::As(inner) => {
                self.canonicalize_pkg_asset_expr_inner(pkg, inner, next);
            }
            out::ExprKind::Index { of, .. } => {
                if let out::ExprKind::List(items) = &mut of.kind {
                    for item in self.meter.each(items.iter_mut()) {
                        self.canonicalize_pkg_asset_expr_inner(pkg, item, next);
                    }
                }
            }
            _ => {}
        }
    }

    /// Returns `true` when any value-yielding leaf of `expr` is NOT a plain
    /// string literal (e.g. a `derive`, `state`, `prop`, or conditional branch
    /// holding one), meaning runtime evaluation could still produce a
    /// package-relative path that needs remapping to `@pkg/<pkg>/<rel>`.
    fn expr_needs_pkg_remap(&self, expr: &out::Expr, depth: usize) -> bool {
        if depth > 64 || !self.meter.charge(1) {
            return true;
        }
        let next = depth.saturating_add(1);
        match &expr.kind {
            out::ExprKind::Text(_) => false,
            out::ExprKind::If { then, otherwise, .. } => {
                self.expr_needs_pkg_remap(then, next) || self.expr_needs_pkg_remap(otherwise, next)
            }
            out::ExprKind::Match { cases, .. } => {
                self.meter.each(cases).any(|case| self.expr_needs_pkg_remap(&case.value, next))
            }
            out::ExprKind::Binary { operator: syn::Operator::Otherwise, left, right } => {
                self.expr_needs_pkg_remap(left, next) || self.expr_needs_pkg_remap(right, next)
            }
            out::ExprKind::Unwrap(inner) | out::ExprKind::As(inner) => {
                self.expr_needs_pkg_remap(inner, next)
            }
            _ => true,
        }
    }

    /// When an asset expression in an external `[lib]` file may evaluate at
    /// runtime through a `derive`/`state`/prop (including inside an `if` or
    /// `match` branch) to a package-relative path, wraps `expr` in conditional
    /// remaps so runtime evaluation matches the canonical `@pkg/<pkg>/<rel>`
    /// asset keys.
    fn wrap_pkg_asset_remaps<T>(
        &self,
        file: usize,
        expr: out::Expr,
        resolved: &[T],
        path_of: impl Fn(&T) -> &str,
    ) -> out::Expr {
        let Some(pkg) = self
            .files
            .get(file)
            .filter(|info| info.external)
            .and_then(|info| info.package)
        else {
            return expr;
        };
        if resolved.is_empty() || !self.expr_needs_pkg_remap(&expr, 0) {
            return expr;
        }
        let prefix = format!("{}{pkg}/", crate::library::PACKAGE_ASSET_PREFIX);
        let span = expr.span;
        let mut wrapped = expr.clone();
        for item in self.meter.each(resolved) {
            let canonical = path_of(item);
            let Some(rel) = canonical.strip_prefix(prefix.as_str()) else {
                continue;
            };
            let cond = out::Expr {
                span,
                ty: Ty::Boolean,
                kind: out::ExprKind::Binary {
                    operator: syn::Operator::Equal,
                    left: Box::new(expr.clone()),
                    right: Box::new(out::Expr {
                        span,
                        ty: Ty::Text,
                        kind: out::ExprKind::Text(rel.to_owned()),
                    }),
                },
            };
            wrapped = out::Expr {
                span,
                ty: Ty::Text,
                kind: out::ExprKind::If {
                    condition: Box::new(cond),
                    then: Box::new(out::Expr {
                        span,
                        ty: Ty::Text,
                        kind: out::ExprKind::Text(canonical.to_owned()),
                    }),
                    otherwise: Box::new(wrapped),
                },
            };
        }
        wrapped
    }

    /// The row handed in for the file of the folder (or owning `[lib]` package)
    /// at `path`, written at `at`, which an `image` or a `font` names. A path
    /// no row has is refused (`asset.missing`), with the edit to the one path
    /// near it, when there is one.
    pub(super) fn asset_row(&mut self, file: usize, at: Span, path: &str) -> Option<crate::Asset<'a>> {
        let rows = self.assets;
        let owner_pkg = self
            .files
            .get(file)
            .filter(|info| info.external)
            .and_then(|info| info.package);
        if let Some(pkg) = owner_pkg {
            let canonical = crate::library::package_asset_path(pkg, path);
            self.meter.charge(canonical.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
            let found = rows.partition_point(|row| row.path < canonical.as_str());
            if let Some(row) = rows.get(found).filter(|row| row.path == canonical.as_str()) {
                return Some(*row);
            }
            let prefix = format!("{}{pkg}/", crate::library::PACKAGE_ASSET_PREFIX);
            let said = format!("no file of package `{pkg}` is `{path}`");
            let pick = self.pick(path, |visit| {
                for row in rows { // unmetered: each charged by the visit
                    if let Some(rel) = row.path.strip_prefix(prefix.as_str()) {
                        visit(rel, What::Word("a file of the package"));
                    }
                }
            });
            let fix = ids::ASSET_MISSING.remedy();
            match pick {
                Pick::One(name, _) => {
                    let write = words::quoted(name).map(|text| Edit { at, text });
                    let message = format!("{said}; `{name}` is a file of the package");
                    self.raise(Raised { write, ..Raised::new(file, at, ids::ASSET_MISSING, message, fix) });
                }
                Pick::Many(one, two, count) => {
                    let message = match count.saturating_sub(2) {
                        0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                        more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                    };
                    self.refuse(file, at, ids::ASSET_MISSING, message, fix);
                }
                Pick::Nothing => self.refuse(file, at, ids::ASSET_MISSING, said, fix),
            }
            return None;
        }
        // A binary search of the rows, kept in the order of their paths.
        self.meter.charge(path.len().saturating_mul(usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX)));
        let found = rows.partition_point(|row| row.path < path);
        if let Some(row) = rows.get(found).filter(|row| row.path == path) {
            return Some(*row);
        }
        let said = format!("no file of the folder is `{path}`");
        let pick = self.pick(path, |visit| {
            for row in rows { // unmetered: each charged by the visit
                if !row.path.starts_with(crate::library::PACKAGE_ASSET_PREFIX) {
                    visit(row.path, What::Word("a file of the folder"));
                }
            }
        });
        let fix = ids::ASSET_MISSING.remedy();
        match pick {
            Pick::One(name, _) => {
                let write = words::quoted(name).map(|text| Edit { at, text });
                let message = format!("{said}; `{name}` is a file of the folder");
                self.raise(Raised { write, ..Raised::new(file, at, ids::ASSET_MISSING, message, fix) });
            }
            Pick::Many(one, two, count) => {
                let message = match count.saturating_sub(2) {
                    0 => format!("{said}; `{one}` and `{two}` are each spelled near it"),
                    more => format!("{said}; `{one}`, `{two}` and {more} more are each spelled near it"),
                };
                self.refuse(file, at, ids::ASSET_MISSING, message, fix);
            }
            Pick::Nothing => self.refuse(file, at, ids::ASSET_MISSING, said, fix),
        }
        None
    }

    /// How an `image`'s picture fills its box, `fit=`: `"cover"`,
    /// `"contain"` or `"fill"` ([`Checker::attribute_word`]); a value
    /// worked out is refused (`fit.value`).
    fn image_fit(&mut self, component: usize, file: usize, attribute: &'a syn::Attribute) -> Option<ImageFit> {
        let value = &attribute.value;
        let mut cx = self.cx(Site::Component(component));
        match self.attribute_word(file, Some(&mut cx), words::FIT_WORDS, value) {
            Ok(words::COVER) => Some(ImageFit::Cover),
            Ok(words::CONTAIN) => Some(ImageFit::Contain),
            // The last of its three words.
            Ok(_) => Some(ImageFit::Fill),
            Err(NoWord::Refused) => None,
            Err(NoWord::WorkedOut) => {
                let message = format!("`{}` is fixed when the plan is made: it takes {}, written out in quotes", words::FIT, words::FIT_WORDS.listed("or"));
                self.refuse(file, value.span, ids::FIT_VALUE, message, ids::FIT_VALUE.remedy());
                None
            }
        }
    }

    /// The `id` written on `element`, whose tag is refused, or whose
    /// component is not in reach: kept among the view's names with
    /// nothing said, so a test step that names it says nothing of its
    /// own. The mistake is refused at the tag.
    fn refused_tag_id(&self, element: &'a syn::Element, named: &mut Named<'a>) {
        let written = element
            .arguments
            .iter() // unmetered: walked through `each` below
            .flatten()
            .filter_map(|argument| argument.name.as_ref().map(|name| (name, &argument.value)))
            .chain(element.attributes.iter().map(|attribute| (&attribute.name, &attribute.value))); // unmetered: walked through `each` below
        for (name, value) in self.meter.each(written) {
            if let (true, syn::ExprKind::Text(text)) = (name.text == words::ID, &value.kind) {
                self.meter.charge(text.len());
                named.entry(text.as_str()).or_insert(());
            }
        }
    }

    /// `used`, a component, used in the view of `parent`: one instance of
    /// it. Its props are filled as a route's row fills them
    /// ([`Checker::fill_props`]), read in `parent`, by name, in brackets
    /// or as attributes. Beside them it takes `id`, which names the
    /// instance as an element's names it ([`Self::element_id`]), and where
    /// it is placed, each a look value of `parent` ([`Self::look_value`]),
    /// each where the component has no prop of that name; a pin only as a
    /// child of a `stack` (`pin.outside_stack`). Any other
    /// attribute of an element is refused (`view.use_attribute`), and a
    /// name no attribute has is refused as a prop the component lacks.
    /// What follows its name and the lines beneath it are content, which a
    /// component does not take (`view.use_content`). Its props are read in
    /// `cx`, which with a row of a `for` holds the item and the index too
    /// ([`Cx::with_row`]).
    pub(super) fn use_of(&mut self, mut cx: Cx<'a>, used: usize, element: &'a syn::Element, stack: bool, named: &mut Named<'a>) -> Option<UseDecl> {
        let parent = cx.component()?;
        let file = cx.file();
        let name = &element.tag;
        if let Some(content) = &element.content {
            self.use_content(file, &name.text, content.span);
        }
        // A component the reader refused a line of may have had the prop or
        // slot an attribute or child block names.
        let incomplete = self.incomplete_component(used);
        let target_has_slot = self.components.get(used).is_some_and(|info| info.slot.is_some());
        let mut default_children_syn: Vec<&'a syn::Node> = Vec::new();
        let mut named_slots: Vec<crate::checked::NamedSlotFill> = Vec::new();
        let mut seen_named_slots: HashMap<&'a str, Span> = HashMap::new();
        let mut overrides: Vec<crate::checked::UseOverride> = Vec::new();
        let mut seen_overrides: HashMap<String, Span> = HashMap::new();
        for child in self.meter.each(&element.children) {
            if let syn::Node::Element(slot_el) = child
                && slot_el.tag.text == words::SLOT
            {
                if self.row_words.is_some() {
                    self.use_content(file, &name.text, slot_el.span);
                    continue;
                }
                let slot_name = match &slot_el.content {
                    Some(expr)
                        if slot_el.arguments.is_none()
                            && slot_el.attributes.is_empty()
                            && slot_el.parts.is_empty() =>
                    {
                        match &expr.kind {
                            syn::ExprKind::Name(s) => Some((s.as_str(), expr.span)),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let Some((slot_str, name_span)) = slot_name else {
                    let message = format!(
                        "expected `{} <name>` with no attributes beneath a use of `{}`",
                        words::SLOT,
                        name.text
                    );
                    self.refuse(file, slot_el.span, ids::SYNTAX_EXPECTED, message, ids::SYNTAX_EXPECTED.remedy());
                    continue;
                };
                let head_span = Span::new(slot_el.tag.span.start, name_span.end);
                let target_has_named = self
                    .components
                    .get(used)
                    .is_some_and(|info| info.named_slots.contains_key(slot_str));
                if !target_has_named {
                    if !incomplete {
                        let message = format!("`{}` declares no `{} {slot_str}`", name.text, words::SLOT);
                        self.refuse(file, name_span, ids::VIEW_SLOT_UNKNOWN, message, ids::VIEW_SLOT_UNKNOWN.remedy());
                    }
                    continue;
                }
                if let Some(&first_at) = seen_named_slots.get(slot_str) {
                    let message = format!("`{} {slot_str}` is given twice on this use of `{}`", words::SLOT, name.text);
                    let also = vec![Seen { file, at: first_at, note: format!("the first `{} {slot_str}` is here", words::SLOT) }];
                    self.raise(Raised { also, ..Raised::new(file, head_span, ids::VIEW_SLOT_TWICE, message, ids::VIEW_SLOT_TWICE.remedy()) });
                    continue;
                }
                seen_named_slots.insert(slot_str, head_span);
                let nodes = self.view_nodes(parent, &slot_el.children, false, Held::Element, named);
                named_slots.push(crate::checked::NamedSlotFill {
                    name: syn::Name { text: slot_str.to_owned(), span: name_span },
                    span: slot_el.span,
                    nodes,
                });
            } else if let syn::Node::Element(override_el) = child
                && override_el.tag.text == words::OVERRIDE
            {
                if self.row_words.is_some() {
                    let message = format!(
                        "`{}` overrides an element inside a component use, not on a route stack row",
                        words::OVERRIDE
                    );
                    self.refuse(file, override_el.tag.span, ids::OVERRIDE_OUTSIDE_USE, message, ids::OVERRIDE_OUTSIDE_USE.remedy());
                    continue;
                }
                if let Some(ov) = self.parse_use_override(parent, file, &name.text, override_el, &mut seen_overrides) {
                    overrides.push(ov);
                }
            } else {
                default_children_syn.push(child);
            }
        }
        let children = if default_children_syn.is_empty() {
            Vec::new()
        } else if target_has_slot && self.row_words.is_none() {
            let mut checked_default = Vec::new();
            for child in self.meter.each(&element.children) {
                if let syn::Node::Element(block_el) = child
                    && (block_el.tag.text == words::SLOT || block_el.tag.text == words::OVERRIDE)
                {
                    continue;
                }
                let nodes = self.view_nodes(parent, core::slice::from_ref(child), false, Held::Element, named);
                checked_default.extend(self.meter.each(nodes));
            }
            checked_default
        } else {
            for child in self.meter.each(default_children_syn) {
                let at = match child {
                    syn::Node::Element(child) => child.span,
                    syn::Node::If { span, .. } | syn::Node::IfCase { span, .. } | syn::Node::For { span, .. } | syn::Node::Match { span, .. } => *span,
                };
                self.use_content(file, &name.text, at);
            }
            Vec::new()
        };
        if let Some(args) = &element.arguments {
            self.refuse_spread_arguments(file, args, &format!("component `{}`", name.text));
        }
        let one_root = self.use_has_one_root(used);
        let written = element
            .arguments
            .iter() // unmetered: walked through `each` below
            .flatten()
            .filter(|argument| argument.spread.is_none())
            .map(|argument| (argument.name.as_ref(), &argument.value, argument.span))
            .chain(element.attributes.iter().map(|attribute| (Some(&attribute.name), &attribute.value, attribute.span))); // unmetered: walked through `each` below
        let mut props = Vec::new();
        let mut given: HashMap<&'a str, ()> = HashMap::new();
        let mut id = None;
        let mut shared_element = None;
        let mut scheme = None;
        let mut attributes = Vec::new();
        let mut inline_root_attrs = Vec::new();
        let mut inline_root_press: Option<Press> = None;
        let mut inline_root_first_span: Option<Span> = None;
        for (written_name, value, span) in self.meter.each(written) {
            let Some(attribute) = written_name.filter(|attribute| {
                let text = attribute.text.as_str();
                let prop = matches!(self.components.get(used).and_then(|info| info.members.get(text)), Some(Member::Prop(_)));
                !prop
                    && (text == words::ID
                        || text == words::SHARED_ELEMENT
                        || words::USE_PLACEMENT.contains(&text)
                        || words::attribute_word(text)
                        || (self.table.is_some() && super::router::ROW_WORDS.contains(&text))) // unmetered: fixed lists of words
            }) else {
                props.push((written_name, value, span));
                continue;
            };
            let text = attribute.text.as_str();
            if given.insert(text, ()).is_some() {
                let message = format!("`{text}` is given twice on this use of `{}`", name.text);
                self.refuse(file, attribute.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
            } else if self.table.is_some() && super::router::ROW_WORDS.contains(&text) { // unmetered: five words
                match self.row_words.as_mut() {
                    Some(row) => {
                        let written = Some((attribute, value, span));
                        match text {
                            words::PRESENTATION => row.presentation = written,
                            words::DETENT => row.detent = written,
                            words::PRESENTATION_TIMING => row.presentation_timing = written,
                            words::PRESENTATIONEND => row.presentationend = written,
                            _ => row.swipe = written,
                        }
                    }
                    None => self.row_word_misplaced(file, attribute, value, &name.text),
                }
            } else if text == words::ID {
                if !incomplete && !one_root {
                    self.use_needs_one_root(file, attribute.span, &name.text, text);
                } else {
                    id = self.element_id(file, value, named);
                }
            } else if text == words::SHARED_ELEMENT {
                if self.row_words.is_some() {
                    self.use_attribute(file, used, attribute);
                } else if !incomplete && !one_root {
                    self.use_needs_one_root(file, attribute.span, &name.text, text);
                } else {
                    shared_element = Some(self.label(parent, value));
                }
            } else if text == words::COLOR_SCHEME {
                scheme = self.color_scheme_in(Site::Component(parent), file, value);
            } else if text == words::TRANSITION {
                // A use's `transition` eases where it is placed: its
                // placement keys, which land on its root element.
                if !incomplete && !one_root {
                    self.use_needs_one_root(file, attribute.span, &name.text, text);
                } else if let Some(shown) = self.transition(file, value) {
                    attributes.push(AttributeDecl { span, name: attribute.clone(), value: shown, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() });
                }
            } else if words::USE_PLACEMENT.contains(&text) { // unmetered: a fixed list of words
                if !incomplete && !one_root {
                    self.use_needs_one_root(file, attribute.span, &name.text, text);
                } else if !stack && words::PINS.contains(&text) { // unmetered: four words
                    self.pin_outside_stack(file, attribute, "use");
                } else if let Some(takes) = words::takes(text) {
                    if let Some(shown) = self.look_value(file, Within::Tag(parent), text, takes, value) {
                        attributes.push(AttributeDecl { span, name: attribute.clone(), value: shown, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() });
                    }
                } else {
                    self.unwritten_property(file, attribute);
                }
            } else if self.row_words.is_none() && text == words::PRESS {
                if !incomplete && !one_root {
                    self.use_needs_one_root(file, attribute.span, &name.text, text);
                } else {
                    inline_root_first_span.get_or_insert(attribute.span);
                    inline_root_press = self.press(parent, value);
                }
            } else if self.row_words.is_none() && let Some(takes) = words::takes(text) {
                if !incomplete && !one_root {
                    self.use_needs_one_root(file, attribute.span, &name.text, text);
                } else if let Some(shown) = self.look_value(file, Within::Tag(parent), text, takes, value) {
                    inline_root_first_span.get_or_insert(attribute.span);
                    inline_root_attrs.push(AttributeDecl { span, name: attribute.clone(), value: shown, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() });
                }
            } else if !incomplete {
                self.use_attribute(file, used, attribute);
            }
        }
        // Each side of a `padding` or `margin` is a longhand of its own,
        // where the use is placed as where an element is.
        let attributes = self.apart(attributes);
        if !inline_root_attrs.is_empty() || inline_root_press.is_some() {
            let root_span = inline_root_first_span.unwrap_or(name.span);
            if let Some(&block_at) = seen_overrides.get(words::ROOT) {
                let message = format!(
                    "root overrides on `{}` are written both on the use line and in `{} \"{}\"`",
                    name.text,
                    words::OVERRIDE,
                    words::ROOT
                );
                let also = vec![Seen { file, at: root_span, note: "the inline root override is here".to_owned() }];
                self.raise(Raised { also, ..Raised::new(file, block_at, ids::OVERRIDE_TWICE, message, ids::OVERRIDE_TWICE.remedy()) });
            } else {
                overrides.insert(0, crate::checked::UseOverride {
                    span: element.span,
                    target: syn::Text { text: words::ROOT.to_owned(), span: root_span },
                    inline_root: true,
                    attributes: self.apart(inline_root_attrs),
                    press: inline_root_press,
                    content: None,
                    symbol_box: None,
                });
            }
        }
        // Check for duplicate placement attributes repeated inside an explicit `override "root"`.
        if let Some(root_ov) = self.meter.each(&overrides).find(|ov| !ov.inline_root && ov.target.text == words::ROOT) {
            for ov_attr in self.meter.each(&root_ov.attributes) {
                if self.meter.each(&attributes).any(|a| a.name.text == ov_attr.name.text) {
                    let message = format!(
                        "`{}` is given both on this use of `{}` and in `{} \"{}\"`",
                        ov_attr.name.text,
                        name.text,
                        words::OVERRIDE,
                        words::ROOT
                    );
                    self.refuse(file, ov_attr.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                }
            }
        }
        // A row of the stack fills its props as a route's row does.
        let filler = if self.row_words.is_some() { Filler::Row { name: name.span } } else { Filler::Use { parent, name: name.span } };
        let fills = self.fill_props(&mut cx, used, props, filler)?;
        self.uses.push((parent, Edge { to: used, at: name.span }));
        Some(UseDecl {
            span: element.span,
            name: name.clone(),
            component: ComponentId(used),
            id,
            shared_element,
            fills,
            attributes,
            scheme,
            server: cx.server,
            children,
            named_slots,
            overrides,
            slot_fill: None,
            slot_target: None,
            named_slot_targets: Vec::new(),
            placement_carrier: false,
        })
    }

    /// Refuses content handed to a use of `component` at `at`: what
    /// follows its name, or a line beneath it (`view.use_content`).
    fn use_content(&mut self, file: usize, component: &str, at: Span) {
        let message = format!("`{component}` takes no content from where it is used: the lines beneath a use are its props, and what differs is handed in as a prop");
        self.refuse(file, at, ids::VIEW_USE_CONTENT, message, ids::VIEW_USE_CONTENT.remedy());
    }

    /// Whether `used`'s view is one element that is always there: one top-level
    /// tag, ignoring library tags (which attach to elements rather than
    /// becoming view nodes).
    fn use_has_one_root(&self, used: usize) -> bool {
        let mut current = used;
        let mut seen = Vec::new();
        loop {
            if !self.meter.charge(seen.len().saturating_add(1)) {
                // Out of work: one step through a wrapper, and the scan of those already seen, each charged.
                return true;
            }
            if seen.contains(&current) {
                // A cycle is refused by `view.uses_itself`; do not also refuse `view.use_one_root`.
                return true;
            }
            seen.push(current);
            let Some(nodes) = self.components.get(current).and_then(|info| info.view_syntax) else {
                return false;
            };
            let mut only: Option<&syn::Node> = None;
            for node in self.meter.each(nodes) {
                if let syn::Node::Element(element) = node
                    && self
                        .library_tag_of(current, element)
                        .is_some_and(|declared| !self.is_library_widget_tag(declared))
                {
                    continue;
                }
                if only.is_some() {
                    return false;
                }
                only = Some(node);
            }
            let Some(syn::Node::Element(element)) = only else {
                return false;
            };
            if element.tag.text == words::CHILDREN {
                return false;
            }
            if words::TAGS.contains(&element.tag.text.as_str())
                || self
                    .library_tag_of(current, element)
                    .is_some_and(|declared| self.is_library_widget_tag(declared))
                || (self.allow_host_modules && self.host_modules.contains(element.tag.text.as_str()))
            {
                return true;
            }
            let cx = self.cx(Site::Component(current));
            match self.find(&cx, element.tag.text.as_str(), Space::Value) {
                Found::Item(Item::Component(next)) => current = next,
                _ => return false,
            }
        }
    }

    /// Refuses placement, `id=`, or `transition=` on a use of `component`
    /// whose view does not have one root element (`view.use_one_root`).
    fn use_needs_one_root(&mut self, file: usize, at: Span, component: &str, attribute: &str) {
        let message = format!("`{attribute}` on this use of `{component}` needs `{component}` to have one root element that is always there");
        self.refuse(file, at, ids::VIEW_USE_ONE_ROOT, message, ids::VIEW_USE_ONE_ROOT.remedy());
    }

    /// `for name in list key=value`, or `for name, index in list
    /// key=value`, in the view of `component`, and the use beneath it: one
    /// row for each item of the list ([`ForDecl`]). Its names are new where
    /// they are written, by the rule a `let`'s name goes through, and not
    /// each other's. Its line takes `key=` once and nothing else
    /// (`for.no_key`, `attribute.twice`, `for.attribute`). The list is a
    /// list of the component ([`Self::row_list`]), the key is read from the
    /// item ([`Self::row_key`]), and what it holds is one use of a
    /// component ([`Self::row_use`]), read with the item and the index.
    /// `None` when any of it is refused; what it holds is checked still.
    fn for_node(&mut self, component: usize, line: ForLine<'a>, stack: bool, named: &mut Named<'a>) -> Option<ForDecl> {
        let file = self.site_file(Site::Component(component));
        let ForLine { span, item, index, list, attributes, body } = line;
        self.not_reserved(file, item, Declares::Value);
        let own = self.cx(Site::Component(component));
        self.row_name_free(&own, item, "item");
        if let Some(index) = index {
            self.not_reserved(file, index, Declares::Value);
            // The index's name is not the item's either.
            let item_row = Row { item: item.text.as_str(), index: None };
            let with_item = self.cx(Site::Component(component)).with_row(item_row, poison());
            self.row_name_free(&with_item, index, "index");
        }
        let mut key = None;
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            if name != words::KEY {
                let message = format!("this `{}` line gives `{name}`, and it takes `{}=` and nothing else", words::FOR, words::KEY);
                self.refuse(file, attribute.name.span, ids::FOR_ATTRIBUTE, message, ids::FOR_ATTRIBUTE.remedy());
            } else if key.is_some() {
                let message = format!("`{name}` is given twice on this `{}`", words::FOR);
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
            } else {
                key = Some(&attribute.value);
            }
        }
        if key.is_none() {
            let message = format!("this `{0}` gives its rows no `{1}=`, by which a row keeps its state when the list changes", words::FOR, words::KEY);
            self.refuse(file, for_word(span), ids::FOR_NO_KEY, message, ids::FOR_NO_KEY.remedy());
        }
        let checked = self.row_list(component, list);
        // With its list refused, what each item is is not known, and what
        // reads it is not refused again.
        let item_ty = checked.as_ref().map_or_else(poison, |(_, item)| item.clone());
        let row_media = checked
            .as_ref()
            .and_then(|(list_expr, _)| self.eval_media_list_items(component, list_expr, file));
        let row_source = checked.as_ref().map(|(list_expr, _)| list_expr.clone());
        let row = Row { item: item.text.as_str(), index: index.map(|index| index.text.as_str()) };
        let key = key.map(|written| self.row_key(component, row, item_ty.clone(), written));
        let before = self.refusals.len();
        self.view_rows.push((row, item_ty));
        self.view_row_media.push(row_media);
        self.view_row_sources.push(row_source);
        let mut checked_body = self.view_nodes(component, body, stack, Held::Element, named);
        self.view_rows.pop();
        self.view_row_media.pop();
        self.view_row_sources.pop();
        if !body.is_empty() && checked_body.is_empty() && self.refusals.len() > before {
            return None;
        }
        let ((list, item_ty), key) = (checked?, key??);
        // The names, copied once.
        self.meter.charge(item.text.len().saturating_add(index.map_or(0, |index| index.text.len())));
        if body.len() == 1
            && checked_body.len() == 1
            && matches!(checked_body.first(), Some(ViewNode::Use(u)) if u.shared_element.is_none())
            && let Some(ViewNode::Use(used)) = checked_body.pop()
        {
            return Some(ForDecl { span, name: item.clone(), index: index.cloned(), list, item: item_ty, key, row: used, body: Vec::new(), inline: false });
        }
        let placeholder = UseDecl {
            span,
            name: item.clone(),
            component: ComponentId(component),
            id: None,
            shared_element: None,
            fills: Vec::new(),
            attributes: Vec::new(),
            scheme: None,
            server: false,
            children: Vec::new(),
            named_slots: Vec::new(),
            overrides: Vec::new(),
            slot_fill: None,
            slot_target: None,
            named_slot_targets: Vec::new(),
            placement_carrier: false,
        };
        Some(ForDecl { span, name: item.clone(), index: index.cloned(), list, item: item_ty, key, row: placeholder, body: checked_body, inline: true })
    }

    /// The list a `for` in the view of `component` shows a row for each
    /// item of, and the type of each item. One written out with more items
    /// than a `for` shows is refused at the first past the bound
    /// (`limit.rows`); any other value is held to a list where it is
    /// written (`type.mismatch`, `optional.unguarded`).
    fn row_list(&mut self, component: usize, list: &'a syn::Expr) -> Option<(out::Expr, Ty)> {
        let file = self.site_file(Site::Component(component));
        let max_rows = primer_plan::PlanLimits::for_budget(self.budget).max_rows as usize;
        if let syn::ExprKind::List(items) = &list.kind
            && let Some(past) = items.get(max_rows)
        {
            let message = format!("a `{}` shows at most {max_rows} rows, and this list holds {} items", words::FOR, items.len());
            self.refuse(file, past.span, ids::LIMIT_ROWS, message, ids::LIMIT_ROWS.remedy());
            return None;
        }
        let mut cx = self.cx(Site::Component(component));
        let checked = self.expr(&mut cx, list, None);
        let want = match &checked.ty {
            Ty::List(item) => {
                let item = (**item).clone();
                return Some((checked, item));
            }
            ty if is_poison(ty) => return None,
            ty => match bare(ty) {
                Ty::List(item) => Ty::List(item.clone()),
                other => Ty::List(Box::new(other.clone())),
            },
        };
        self.fit(&cx, &want, &checked, Some(list), &Expected::by(Plain::ForList));
        None
    }

    /// A `for`'s key, `written`, in the view of `component`, read with the
    /// item, of type `item`, and the index in reach: it reads the item and
    /// values written out alone (`for.key_reads`, [`Self::key_reach`]), and
    /// it is one of the kinds a key is, never optional (`for.key_kind`).
    /// `None` when it is refused.
    fn row_key(&mut self, component: usize, row: Row<'a>, item: Ty, written: &'a syn::Expr) -> Option<out::Expr> {
        let file = self.site_file(Site::Component(component));
        let saved_rows = core::mem::take(&mut self.view_rows);
        let saved_row_media = core::mem::take(&mut self.view_row_media);
        let saved_row_sources = core::mem::take(&mut self.view_row_sources);
        let mut cx = self.cx(Site::Component(component)).with_row(row, item);
        let before = self.refusals.len();
        let key = self.expr(&mut cx, written, None);
        self.view_rows = saved_rows;
        self.view_row_media = saved_row_media;
        self.view_row_sources = saved_row_sources;
        if self.refusals.len() > before || is_poison(&key.ty) {
            return None;
        }
        if let Some((at, what)) = self.key_reach(&key) {
            let message = format!("this key reads {what}, and a `{}`'s key reads only `{}` and values written out", words::FOR, row.item);
            self.refuse(file, at, ids::FOR_KEY_READS, message, ids::FOR_KEY_READS.remedy());
            return None;
        }
        let message = match &key.ty {
            Ty::Number | Ty::Boolean | Ty::Text | Ty::Enum(_) | Ty::Duration | Ty::Moment => return Some(key),
            Ty::Optional(_) => format!("this key may be `{}`, and a row's key never is", words::NONE),
            other => format!(
                "this key is a `{}`, and a row's key is a `{}`, a `{}`, a `{}`, an enum value, a `{}` or a `{}`",
                self.show(other),
                words::NUMBER,
                words::BOOLEAN,
                words::STRING,
                words::DURATION,
                words::MOMENT
            ),
        };
        self.refuse(file, key.span, ids::FOR_KEY_KIND, message, ids::FOR_KEY_KIND.remedy());
        None
    }

    /// Where a `for`'s key first reads something other than its item
    /// (parameter 0) and what is written out, and what that is; `None` when
    /// it reads nothing else. A function reads only what it is handed,
    /// unless a host answers it. Walked iteratively with a work list so nested
    /// `match` subjects cannot overflow the stack.
    fn key_reach(&self, key: &out::Expr) -> Option<(Span, &'static str)> {
        use out::{Call, ExprKind as Kind, Part, Read};
        let mut work: Vec<(&out::Expr, Option<Span>)> = vec![(key, None)];
        while let Some((expr, outer_span)) = work.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            let report = |what: &'static str| Some((outer_span.unwrap_or(expr.span), what));
            match &expr.kind {
                Kind::Number(_) | Kind::Boolean(_) | Kind::Text(_) | Kind::None | Kind::Duration(_) | Kind::Refused => {}
                Kind::Read(read) => match read {
                    Read::Parameter(0) | Read::Value { .. } => {}
                    Read::Parameter(_) => return report("the index"),
                    Read::Prop(_) => return report("a prop"),
                    Read::State(_) => return report("a state"),
                    Read::Derive(_) => return report("a derive"),
                    Read::Fact(_) => return report("a fact"),
                    Read::Resource(_) => return report("a resource"),
                    Read::AppOpen => return report("`app.open`, which asks whether the app is open"),
                    Read::Mutation(_) => return report("a mutation"),
                    Read::Asked(_) => return report("a resource that asks a source"),
                    Read::Let(_) => return report("a `let`"),
                    // What was matched, where the case name is read: nothing
                    // more when the `match` is in the key itself.
                    Read::Matched(id) => {
                        if let Some(subject) = self.matched_subject(*id) {
                            work.push((subject, outer_span.or(Some(expr.span))));
                        }
                    }
                },
                Kind::Template(parts) => {
                    for part in self.meter.each(parts.iter().rev()) {
                        if let Part::Value(value) = part {
                            work.push((value, outer_span));
                        }
                    }
                }
                Kind::List(items) => {
                    for item in self.meter.each(items.iter().rev()) {
                        work.push((item, outer_span));
                    }
                }
                Kind::Field { of, .. }
                | Kind::Unwrap(of)
                | Kind::Not(of)
                | Kind::Negative(of)
                | Kind::IsVariant { value: of, .. }
                | Kind::As(of)
                | Kind::Given { value: of, .. } => work.push((of, outer_span)),
                Kind::Index { of, index } => {
                    work.push((index, outer_span));
                    work.push((of, outer_span));
                }
                Kind::Call(Call::Shape { spread, fields, .. }) => {
                    for field in self.meter.each(fields.iter().rev()) {
                        if let crate::checked::ShapeField::Explicit(expr) = field {
                            work.push((expr, outer_span));
                        }
                    }
                    if let Some(base) = spread.as_deref() {
                        work.push((base, outer_span));
                    }
                }
                Kind::Call(Call::TaggedVariant { arguments, .. }) => {
                    for arg in self.meter.each(arguments.iter().rev()) {
                        work.push((arg, outer_span));
                    }
                }
                Kind::Call(Call::Function { arguments, .. }) => {
                    for argument in self.meter.each(arguments.iter().rev()) {
                        work.push((&argument.value, outer_span));
                    }
                }
                Kind::Call(
                    Call::Pending(_) | Call::Failed(_) | Call::Failure(_) | Call::ReadPending(_) | Call::ReadFailed(_) | Call::ReadFailure(_) | Call::Current(_),
                ) => return report("what a send or a resource is doing"),
                Kind::Call(Call::Since(_)) => return report("how long ago something was"),
                Kind::Call(Call::Env(_)) => return report("the environment"),
                Kind::Call(Call::HasSlot(_)) => {}
                Kind::Call(
                    Call::Valid { of, .. }
                    | Call::Problem { of, .. }
                    | Call::BuiltinLength(of)
                    | Call::BuiltinAbs(of)
                    | Call::BuiltinParseInt(of)
                    | Call::BuiltinParseNumber(of)
                    | Call::BuiltinRound { value: of, .. }
                    | Call::BuiltinSum { list: of, .. }
                    | Call::BuiltinSortBy { list: of, .. },
                ) => work.push((of, outer_span)),
                Kind::Call(Call::BuiltinParseDigits { text, width }) => {
                    work.push((width, outer_span));
                    work.push((text, outer_span));
                }
                Kind::Call(
                    Call::BuiltinMap { list, body, .. }
                    | Call::BuiltinFilter { list, body, .. }
                    | Call::BuiltinFind { list, body, .. }
                    | Call::BuiltinAny { list, body, .. }
                    | Call::BuiltinAll { list, body, .. }
                    | Call::BuiltinCount { list, body, .. },
                ) => {
                    work.push((body, outer_span));
                    work.push((list, outer_span));
                }
                Kind::Call(
                    Call::BuiltinContains { list, value }
                    | Call::BuiltinRemove { list, value }
                    | Call::BuiltinAppend { list, value }
                    | Call::BuiltinToggle { list, value },
                ) => {
                    work.push((value, outer_span));
                    work.push((list, outer_span));
                }
                Kind::Call(Call::Router(_)) => return report("a state"),
                Kind::Binary { left, right, .. } => {
                    work.push((right, outer_span));
                    work.push((left, outer_span));
                }
                Kind::If { condition, then, otherwise } => {
                    work.push((otherwise, outer_span));
                    work.push((then, outer_span));
                    work.push((condition, outer_span));
                }
                Kind::Match { value, cases } => {
                    for case in self.meter.each(cases.iter().rev()) {
                        work.push((&case.value, outer_span));
                    }
                    work.push((value, outer_span));
                }
            }
        }
        None
    }

    /// Refuses each pin of `element`, whose parent is not a `stack`
    /// (`pin.outside_stack`): one written on it at its name, and those the
    /// style its `class=` chooses gives, once, at the `class=`.
    fn pins_outside_stack(&mut self, file: usize, element: &'a syn::Element, placed: &[AttributeDecl]) {
        let mut from_style = None;
        for attribute in self.meter.each(placed) {
            let name = attribute.name.text.as_str();
            if !words::PINS.contains(&name) { // unmetered: four words
                continue;
            }
            match self.meter.each(&element.attributes).find(|written| written.name.text == name) {
                Some(written) => self.pin_outside_stack(file, &written.name, "element"),
                None => {
                    from_style.get_or_insert(name);
                }
            }
        }
        let class = self.meter.each(&element.attributes).find(|written| written.name.text == words::CLASS);
        if let (Some(name), Some(class)) = (from_style, class) {
            let message = format!("the style `{}=` chooses gives `{name}`, which pins a child of a `{}`, and this element's parent is not one", words::CLASS, words::STACK);
            self.refuse(file, class.span, ids::PIN_OUTSIDE_STACK, message, ids::PIN_OUTSIDE_STACK.remedy());
        }
    }

    /// Refuses the pin `name` on an element or a use, `what`, whose parent
    /// is not a `stack` (`pin.outside_stack`).
    pub(super) fn pin_outside_stack(&mut self, file: usize, name: &syn::Name, what: &str) {
        let message = format!("`{}` pins a child of a `{}`, and this {what}'s parent is not one", name.text, words::STACK);
        self.refuse(file, name.span, ids::PIN_OUTSIDE_STACK, message, ids::PIN_OUTSIDE_STACK.remedy());
    }

    /// Refuses an attribute of an element, `name`, on a use of `component`
    /// that has no prop of that name (`view.use_attribute`): how a
    /// component looks, what it is to a screen reader and what a tap on it
    /// runs are its own, so what differs between two uses is a prop.
    fn use_attribute(&mut self, file: usize, component: usize, name: &'a syn::Name) {
        let Some(info) = self.components.get(component) else { return };
        let component = info.syntax.name.text.as_str();
        let attribute = name.text.as_str();
        let message = format!(
            "`{component}` has no prop `{attribute}`, and a use takes its props, `{}` and where it is placed: how `{component}` looks and what it does are its own",
            words::ID
        );
        let fix = Remedy::written(
            Written::UseAttribute,
            format!("Hand it in as a prop: declare `{attribute}` in the `{}` of `{component}`, give it here as `{attribute}=…`, and read it in `{component}`'s view.", words::PROPS),
        );
        self.refuse(file, name.span, ids::VIEW_USE_ATTRIBUTE, message, fix);
    }

    /// An attribute `tag` does not take (`view.unknown_attribute`), named
    /// with the nearest that it does. What it is given is not read, so it
    /// writes nothing the scene could not carry.
    fn unknown_attribute(&mut self, file: usize, tag: &'static str, name: &'a syn::Name) {
        let attribute = name.text.as_str();
        let hint = match attribute {
            "hidden" | "show" => format!(": an element is shown under an `{}` line in the view", words::IF),
            "enabled" => format!(": a control that takes no press is given `{}=`", words::DISABLED),
            "active" => format!(
                ": a choice of one from a few is a `{}` with `{}` and `{}=(…)` for each choice, inside a container with `{}`",
                words::BUTTON,
                words::ROLE_WORDS.written(words::RADIO),
                words::CHECKED,
                words::ROLE_WORDS.written("radiogroup")
            ),
            words::FIT => format!(": `{}` goes on an `{}` or `{}`", words::FIT, words::IMAGE, words::VIDEO),
            words::POSTER | words::AUTOPLAY | words::PAUSED | words::MUTED | words::LOOP | words::VOLUME | words::AUDIO | words::PLAYBACK_RATE | words::CURRENT_TIME => {
                format!(": `{attribute}` goes on a `{}`", words::VIDEO)
            }
            words::PLACEHOLDER_COLOR => format!(": color a placeholder with a `{}{}` block under the `{}`", words::PART_MARK, words::PLACEHOLDER, words::INPUT),
            words::PRESS_SCALE | words::ACTIVE_BACKGROUND_COLOR | words::ACTIVE_OPACITY | words::ACTIVE_PRESS_SCALE => {
                format!(": set the pressed look inside a style's `{}{}` part", words::COLON, words::ACTIVE)
            }
            "lines" | "line-clamp" => format!(": cut a long line with `{}=\"nowrap\" {}=\"ellipsis\"`", words::WHITE_SPACE, words::TEXT_OVERFLOW),
            _ if words::TRANSLATE_AXES.contains(&attribute) => words::translate_hint(), // unmetered: two words
            _ => String::new(),
        };
        let message = format!("`{tag}` takes no attribute `{attribute}`{hint}");
        let image = tag == words::IMAGE;
        let video = tag == words::VIDEO;
        let symbol = tag == words::SYMBOL;
        let pick = self.pick(attribute, |visit| {
            let input = tag == words::INPUT;
            let control = tag == words::BUTTON || input;
            for known in [words::ID, words::CLASS, words::PRESS, words::CONTENT_KEY, words::LABEL, words::ROLE] { // unmetered: six, each charged by the visit
                // An `image` or `video` names its file after its tag, never with
                // `text=`, and an `input` shows its `value`, never pressed.
                if !((image || video || symbol || input) && known == words::CONTENT_KEY || input && known == words::PRESS) {
                    visit(known, What::Word("an attribute"));
                }
            }
            if image || video {
                visit(words::FIT, What::Word("an attribute"));
            }
            if video {
                for known in [ // unmetered: fixed list, each charged by the visit
                    words::POSTER,
                    words::AUTOPLAY,
                    words::PAUSED,
                    words::MUTED,
                    words::LOOP,
                    words::VOLUME,
                    words::AUDIO,
                    words::PLAYBACK_RATE,
                    words::CURRENT_TIME,
                    words::VIDEO_ENDED,
                    words::VIDEO_PAUSE,
                    words::VIDEO_PLAYING,
                    words::VIDEO_TIMEUPDATE,
                    words::VIDEO_DURATIONCHANGE,
                ] {
                    visit(known, What::Word("an attribute"));
                }
            }
            if input {
                for known in [primer_plan::property::words::VALUE, primer_plan::property::words::CHANGE, primer_plan::property::words::SUBMIT, words::PLACEHOLDER, words::MAXLENGTH, words::TYPE] { // unmetered: six, each charged by the visit
                    visit(known, What::Word("an attribute"));
                }
            }
            if control {
                visit(words::DISABLED, What::Word("an attribute"));
            }
            if tag == words::BUTTON {
                visit(words::CHECKED, What::Word("an attribute"));
            }
            for (known, _) in words::LOOK { // unmetered: a fixed list of words, each charged by the visit
                visit(known, What::Word("a style property"));
            }
        });
        let fix = if matches!(attribute, "lines" | "line-clamp") {
            Remedy::written(
                Written::LineClampAttribute,
                format!("Cut a long line with `{}=\"nowrap\" {}=\"ellipsis\"`.", words::WHITE_SPACE, words::TEXT_OVERFLOW),
            )
        } else {
            ids::VIEW_UNKNOWN_ATTRIBUTE.remedy()
        };
        self.not_in_set(file, name.span, name.span, ids::VIEW_UNKNOWN_ATTRIBUTE, message, pick, fix, |_| None);
    }

    /// `disabled=busy`: a boolean, on a control (`button`, `input`, `toggle`,
    /// `slider`, `select`, `option`) or a container whose role may be `button`
    /// (of `roles`, [`Self::role`]). On another tag it is refused
    /// (`disabled.not_control`), and what it is given is not read.
    fn disabled(&mut self, component: usize, file: usize, tag: &str, roles: u32, attribute: &'a syn::Attribute) -> Option<Shown> {
        if tag != words::BUTTON
            && tag != words::INPUT
            && tag != words::TOGGLE
            && tag != words::SLIDER
            && tag != words::SELECT
            && tag != words::OPTION
            && roles & role_bit(words::BUTTON) == 0
        {
            let message = format!(
                "`{}` goes on a `{}`, an `{}`, a `{}`, a `{}`, a `{}`, an `{}` or a container with `{}`, and `{tag}` is none of them",
                words::DISABLED,
                words::BUTTON,
                words::INPUT,
                words::TOGGLE,
                words::SLIDER,
                words::SELECT,
                words::OPTION,
                words::ROLE_WORDS.written(words::BUTTON)
            );
            self.refuse(file, attribute.name.span, ids::DISABLED_NOT_CONTROL, message, ids::DISABLED_NOT_CONTROL.remedy());
            return None;
        }
        let mut cx = self.cx(Site::Component(component));
        let value = self.condition(&mut cx, &attribute.value, Condition::Disabled);
        Some(if self.not_written_out(&value).is_some() { Shown::Bound(value) } else { Shown::Fixed(value) })
    }

    /// `checked=on`: a boolean, on a `toggle` or a `button role="radio"` (of
    /// `roles`, [`Self::role`]). Anywhere else it is refused (`checked.not_radio`),
    /// and what it is given is not read.
    fn checked(&mut self, component: usize, file: usize, tag: &str, roles: u32, attribute: &'a syn::Attribute) -> Option<AttributeDecl> {
        if tag != words::TOGGLE && (tag != words::BUTTON || roles != role_bit(words::RADIO)) {
            let message = if tag == words::BUTTON {
                format!("`{}` goes on a radio, and this `{tag}` has no `{}`", words::CHECKED, words::ROLE_WORDS.written(words::RADIO))
            } else {
                format!("`{}` goes on a `{}` or a `{} {}`, and `{tag}` is neither", words::CHECKED, words::TOGGLE, words::BUTTON, words::ROLE_WORDS.written(words::RADIO))
            };
            self.refuse(file, attribute.name.span, ids::CHECKED_NOT_RADIO, message, ids::CHECKED_NOT_RADIO.remedy());
            return None;
        }
        let mut cx = self.cx(Site::Component(component));
        let value = self.condition(&mut cx, &attribute.value, Condition::Checked);
        let value = if self.not_written_out(&value).is_some() { Shown::Bound(value) } else { Shown::Fixed(value) };
        Some(AttributeDecl { span: attribute.span, name: attribute.name.clone(), value, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() })
    }

    /// The type of `role=`, the enum of [`words::ROLE_WORDS`], in their
    /// order. It is made at the first `role=` the program checks, so a
    /// program that writes none spends nothing on it.
    fn role_type(&mut self) -> EnumId {
        match self.role {
            Some(role) => role,
            None => {
                let role = self.enumeration(words::ROLE_WORDS.words);
                self.role = Some(role);
                role
            }
        }
    }

    /// `role="group"`: what the element, a `tag`, is to a screen reader,
    /// one of [`words::ROLE_WORDS`], written out or worked out as the view
    /// runs; and the roles it may be, as a set of their places in
    /// [`words::ROLE_WORDS`] ([`role_bit`]), each of the enum's values it
    /// may be ([`crate::checked::Expr::cases`]) read by its word. A role written out, or a bare word
    /// that names nothing in reach, is read as the attribute's word
    /// ([`Checker::attribute_word`]); a value of another type is refused
    /// where it is written (`type.mismatch`). Each role it may be goes on
    /// `tag` ([`goes`], `role.tag`), and a `role="button"` is `pressed`
    /// (`role.press`). `None` when refused.
    fn role(&mut self, component: usize, file: usize, tag: &'static str, attribute: &'a syn::Attribute, pressed: bool) -> Option<(AttributeDecl, u32)> {
        let role = self.role_type();
        let ty = Ty::Enum(role);
        let value = &attribute.value;
        let mut cx = self.cx(Site::Component(component));
        let word = match &value.kind {
            syn::ExprKind::Text(_) => true,
            syn::ExprKind::Name(name) => self.word(&cx, name).is_none() && matches!(self.find(&cx, name, Space::Value), Found::Nothing),
            _ => false,
        };
        if word && self.attribute_word(file, Some(&mut cx), words::ROLE_WORDS, value).is_err() {
            return None;
        }
        let before = self.refusals.len();
        let expr = self.value(&mut cx, value, &ty, Expected::by(Plain::Role));
        // A value refused, here or where it is read, is no role.
        if self.refusals.len() > before || expr.ty != ty {
            return None;
        }
        let cases = expr.cases();
        let roles = (0..words::ROLE_WORDS.words.len()) // unmetered: a fixed list of words
            .filter(|at| cases & (1 << at) != 0)
            .filter_map(|at| self.member_at(role, at))
            .fold(0, |roles, word| roles | role_bit(word));
        let written = matches!(value.kind, syn::ExprKind::Text(_)) && roles.count_ones() == 1;
        // unmetered: a fixed list of words
        if let Some(role) = words::ROLE_WORDS.words.iter().find(|role| roles & role_bit(role) != 0 && !goes(tag, role)) {
            let message = if written {
                format!("`{tag}` takes no `{}`: {}", words::ROLE_WORDS.written(role), goes_on(role))
            } else {
                // What to write instead: a role written out, or one chosen
                // between the roles the tag takes.
                let takes: Vec<&str> = words::ROLE_WORDS.words.iter().copied().filter(|role| goes(tag, role)).collect(); // unmetered: a fixed list of words
                let quoted: Vec<String> = takes.iter().map(|role| words::quoted(role).unwrap_or_default()).collect(); // unmetered: a fixed list of words
                match takes.first() {
                    Some(first) => format!(
                        "this role may be `{}`, and `{tag}` takes no `{}`: write a role out, such as `{}`, or choose it with `{}` between the roles `{tag}` takes, {}",
                        words::quoted(role).unwrap_or_default(),
                        words::ROLE_WORDS.written(role),
                        words::ROLE_WORDS.written(first),
                        words::IF,
                        words::either(&quoted.iter().map(String::as_str).collect::<Vec<_>>()) // unmetered: a fixed list of words
                    ),
                    None => format!("this role may be `{}`, and `{tag}` takes no `{}=`", words::quoted(role).unwrap_or_default(), words::ROLE),
                }
            };
            self.refuse(file, value.span, ids::ROLE_TAG, message, ids::ROLE_TAG.remedy());
            return None;
        }
        if roles & role_bit(words::BUTTON) != 0 && !pressed {
            let message = format!(
                "a container with `{}` is read as a button, and this `{tag}` takes no press: it has no `{}=`",
                words::ROLE_WORDS.written(words::BUTTON),
                words::PRESS
            );
            self.refuse(file, value.span, ids::ROLE_PRESS, message, ids::ROLE_PRESS.remedy());
            return None;
        }
        let shown = if self.not_written_out(&expr).is_some() { Shown::Bound(expr) } else { Shown::Fixed(expr) };
        Some((AttributeDecl { span: attribute.span, name: attribute.name.clone(), value: shown, from: AttributeFrom::Element, disabled: None, lines: StyleLines::default() }, roles))
    }

    /// `label="Close"`: the words a screen reader says for the element,
    /// a `string` ([`Self::shown_words`]), fixed or read as the view runs.
    /// Whether it names the element is [`crate::emit::semantics::heard`]'s answer.
    pub(super) fn label(&mut self, component: usize, value: &'a syn::Expr) -> Shown {
        let expr = self.shown_words(component, value, Plain::Label);
        if self.not_written_out(&expr).is_some() { Shown::Bound(expr) } else { Shown::Fixed(expr) }
    }

    /// An element's content, given after its tag or as `text=`: a
    /// `string`, on every tag, fixed when it is written out and read as
    /// the view runs otherwise. Any other value is refused where it is
    /// written (`type.mismatch`), with how to write it as a `string`: a
    /// number in a template, words chosen with `if`, or a color or a
    /// length as the look it is.
    fn content(&mut self, component: usize, file: usize, tag: &'static str, value: &'a syn::Expr) -> Content {
        let look = match &value.kind {
            syn::ExprKind::Color(color) => Some(("a color", format!("give the `{tag}` `color={color}` to draw its words in this color"), color.clone())),
            syn::ExprKind::Percent(percent) => {
                Some(("a length", format!("a length is a look, given with an attribute such as `width=\"{percent}%\"`"), format!("{percent}%")))
            }
            _ => None,
        };
        if let Some((what, look, written)) = look {
            self.meter.charge(written.len().saturating_add(look.len()));
            let message = format!("`{tag}` takes its content as a `{}`, and this is {what}", words::STRING);
            let fix = Remedy::written(Written::ContentLook, format!("Write the words to show in quotes, `\"{written}\"`; {look}."));
            self.refuse(file, value.span, ids::TYPE_MISMATCH, message, fix);
            return Content::Fixed(super::poisoned(value.span));
        }
        let expr = self.shown_words(component, value, Plain::Content(tag));
        if self.not_written_out(&expr).is_some() { Content::Bound(expr) } else { Content::Fixed(expr) }
    }

    /// A `string` an element shows or is named by, its content or its
    /// `label`, for the reason `why`. The value is typed as a whole first,
    /// with `string` only a hint to its parts, and then held to `string`
    /// once, at the whole: what has to become words is the whole value,
    /// so a number is refused there, and its template shows the whole of
    /// it as written. Held to `string` part by part, a fix at a part
    /// (a side of an `if`, a case of a `match`) could leave the whole
    /// refused again. An enum's value that fits is turned to its text
    /// ([`super::expr::turned`]), which the scene shows.
    fn shown_words(&mut self, component: usize, value: &'a syn::Expr, why: Plain) -> crate::checked::Expr {
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, value, Some(Want::Hint(&Ty::Text)));
        // A value refused within (an `if` whose sides are a number and a
        // `string`) is refused once, and its own refusal says what to
        // write; a template of it would be refused again.
        if self.refusals.len() == before && self.fit(&cx, &Ty::Text, &expr, Some(value), &Expected::by(why)) {
            return super::expr::turned(&Ty::Text, expr);
        }
        expr
    }

    /// `id="title"`: text written out, the scene name of one object of the
    /// component, an element or the instance a use makes. It is none of
    /// the names an object takes on its own, and no other element's.
    pub(super) fn element_id(&mut self, file: usize, value: &'a syn::Expr, named: &mut Named<'a>) -> Option<syn::Text> {
        let syn::ExprKind::Text(text) = &value.kind else {
            let message = format!("an `{}` is written as text: `{}=\"title\"`", words::ID, words::ID);
            self.refuse(file, value.span, ids::ID_NOT_TEXT, message, ids::ID_NOT_TEXT.remedy());
            return None;
        };
        // Hashed once, and copied once.
        self.meter.charge(text.len().saturating_mul(2));
        if words::GIVEN_NAMES.contains(&text.as_str()) { // unmetered: a fixed list of words
            let message = if text.is_empty() {
                format!("an `{}` names its element, and empty text names nothing: write a name between the quotes", words::ID)
            } else {
                format!("`{text}` is the name of the root object every component has, so no element takes it")
            };
            self.refuse(file, value.span, ids::NAME_RESERVED, message, ids::NAME_RESERVED.remedy());
            return None;
        }
        if named.insert(text.as_str(), ()).is_some() {
            let message = format!("another element of this view is named `{text}` already");
            self.refuse(file, value.span, ids::ID_TWICE, message, ids::ID_TWICE.remedy());
            return None;
        }
        Some(syn::Text { text: text.clone(), span: value.span })
    }

    /// `press=…`: an action of the component or an action prop, with every
    /// value it takes written, since a tap hands it nothing of its own. A
    /// request is the root's alone (`flow.outside_root`).
    /// `change=rename`: an action, or an action prop, whose last value matches
    /// `kind` (`string` for `input`/`select`, `boolean` for `toggle`, `number`
    /// for `slider`), run with the values written here before it. One that takes
    /// none, or another type last, is refused (`event.action`).
    fn changed(&mut self, component: usize, value: &'a syn::Expr, kind: ChangeKind) -> Option<Press> {
        let mut cx = self.later(Site::Component(component));
        let span = value.span;
        let (name, arguments) = called(value).unwrap_or(("", &[]));
        match self.runnable(&cx, value, true, true, super::flow::Offer::Change(component, kind))? {
            // A request is the root's to make, refused by `runnable`.
            Runnable::Request(_) => None,
            Runnable::Action(action) => {
                let count = self.receive_count(Some(component), action);
                let last = count.checked_sub(1).map(|last| self.receive(Some(component), action, last));
                let written = event_value(last.as_ref(), count, kind)?;
                let arguments =
                    self.in_order(&mut cx, span, name, arguments, written, move |checker: &Self, index| {
                        (checker.receive(Some(component), action, index), checker.receives_why(Some(component), action, index))
                    });
                Some(Press::Action { span, action, arguments })
            }
            Runnable::Prop(prop) => {
                let takes = self.prop_takes(&cx, name, span, prop)?;
                let written = event_value(takes.last(), takes.len(), kind)?;
                let expected = self.action_prop_why(Some(component), prop);
                let arguments =
                    self.in_order(&mut cx, span, name, arguments, written, move |_: &Self, index| {
                        (takes.get(index).cloned().unwrap_or_else(poison), expected)
                    });
                Some(Press::Prop { span, prop, arguments })
            }
        }
    }

    /// What `change=`, at `at`, gives `name`, an action or an action prop
    /// whose last value is `last` ([`super::near::Verdict`]).
    pub(super) fn change_verdict(&self, at: Span, name: &str, last: Option<&Ty>, kind: ChangeKind) -> super::near::Verdict {
        let (want, desc) = match kind {
            ChangeKind::Text => (Ty::Text, "the text in the field"),
            ChangeKind::Bool => (Ty::Boolean, "a `boolean`"),
            ChangeKind::Number => (Ty::Number, "a `number`"),
        };
        let takes = match last {
            Some(ty) if *ty == want => return super::near::Verdict::Takes,
            Some(ty) if is_poison(ty) => return super::near::Verdict::Takes,
            Some(ty) => format!("a `{}` last", self.show(ty)),
            None => "nothing".to_string(),
        };
        let message = format!("`{}` runs its action with {desc} last, and `{name}` takes {takes}", primer_plan::property::words::CHANGE);
        super::near::Verdict::Refused(super::near::Said { at, kind: ids::EVENT_ACTION, message, fix: ids::EVENT_ACTION.remedy() })
    }

    /// `timeupdate=on_time` or `durationchange=on_duration`: an action, or an
    /// action prop, whose last value is a `number` (seconds).
    fn video_seconds_event(&mut self, component: usize, event: &'static str, value: &'a syn::Expr) -> Option<Press> {
        let mut cx = self.later(Site::Component(component));
        let span = value.span;
        let (name, arguments) = called(value).unwrap_or(("", &[]));
        match self.runnable(&cx, value, true, true, super::flow::Offer::VideoSeconds(component, event))? {
            Runnable::Request(_) => None,
            Runnable::Action(action) => {
                let count = self.receive_count(Some(component), action);
                let last = count.checked_sub(1).map(|last| self.receive(Some(component), action, last));
                let written = video_seconds_value(last.as_ref(), count)?;
                let arguments = self.in_order(&mut cx, span, name, arguments, written, move |checker: &Self, index| {
                    (checker.receive(Some(component), action, index), checker.receives_why(Some(component), action, index))
                });
                Some(Press::Action { span, action, arguments })
            }
            Runnable::Prop(prop) => {
                let takes = self.prop_takes(&cx, name, span, prop)?;
                let written = video_seconds_value(takes.last(), takes.len())?;
                let expected = self.action_prop_why(Some(component), prop);
                let arguments = self.in_order(&mut cx, span, name, arguments, written, move |_: &Self, index| {
                    (takes.get(index).cloned().unwrap_or_else(poison), expected)
                });
                Some(Press::Prop { span, prop, arguments })
            }
        }
    }

    pub(super) fn video_seconds_verdict(&self, at: Span, event: &'static str, name: &str, last: Option<&Ty>) -> super::near::Verdict {
        let takes = match last {
            Some(Ty::Number) => return super::near::Verdict::Takes,
            Some(ty) if is_poison(ty) => return super::near::Verdict::Takes,
            Some(ty) => format!("a `{}` last", self.show(ty)),
            None => "nothing".to_string(),
        };
        let message = format!("`{event}` runs its action with seconds (`{}`) last, and `{name}` takes {takes}", words::NUMBER);
        super::near::Verdict::Refused(super::near::Said { at, kind: ids::EVENT_ACTION, message, fix: ids::EVENT_ACTION.remedy() })
    }

    /// `value=name`: the `string` an `input` shows, fixed when written out
    /// and read as the view runs otherwise. None written, or a value of
    /// another type, is refused (`input.value`).
    fn input_value(&mut self, component: usize, file: usize, element: &'a syn::Element, value_at: Option<&'a syn::Attribute>) -> Option<Content> {
        let tag = element.tag.text.as_str();
        let Some(attribute) = value_at else {
            let message = format!("this `{tag}` has no `{}=`: nothing gives it the text it shows", primer_plan::property::words::VALUE);
            self.refuse(file, element.tag.span, ids::INPUT_VALUE, message, ids::INPUT_VALUE.remedy());
            return None;
        };
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, &attribute.value, Some(Want::Hint(&Ty::Text)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Text {
            let message = format!("`{}=` gives a `{}`, and an `{tag}` shows a `{}`", primer_plan::property::words::VALUE, self.show(&expr.ty), words::STRING);
            self.refuse(file, attribute.value.span, ids::INPUT_VALUE, message, ids::INPUT_VALUE.remedy());
            return None;
        }
        Some(if self.not_written_out(&expr).is_some() { Content::Bound(expr) } else { Content::Fixed(expr) })
    }

    /// `maxlength=20`: a whole number from 1 to the most an `input` takes,
    /// written out. Anything else is refused (`maxlength.value`).
    fn maxlength(&mut self, file: usize, value: &'a syn::Expr) -> Option<u32> {
        if let syn::ExprKind::Number(number) = value.kind {
            if number.fract() == 0.0 && number >= 1.0 && number <= f64::from(words::MAXLENGTH_MOST) {
                // In range and whole, so it converts exactly.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                return Some(number as u32);
            }
        }
        let written = match &value.kind {
            syn::ExprKind::Number(number) => Some(number.to_string()),
            syn::ExprKind::Text(text) => Some(format!("\"{text}\"")),
            _ => super::expected::spelled(value),
        };
        let message = match written {
            Some(written) => format!("this `{}` is `{written}`: it takes a whole number from 1 to {}, written out", words::MAXLENGTH, words::MAXLENGTH_MOST),
            None => format!("this `{}` is worked out: it takes a whole number from 1 to {}, written out", words::MAXLENGTH, words::MAXLENGTH_MOST),
        };
        self.refuse(file, value.span, ids::MAXLENGTH_VALUE, message, ids::MAXLENGTH_VALUE.remedy());
        None
    }

    /// `type="email"`: the keyboard an `input` asks for, one of
    /// [`InputKind::ALL`] ([`Checker::attribute_word`]); a value worked out
    /// is refused (`input.type`).
    fn input_kind(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<InputKind> {
        let mut cx = self.cx(Site::Component(component));
        match self.attribute_word(file, Some(&mut cx), words::TYPE_WORDS, value) {
            Ok(word) => InputKind::from_word(word),
            Err(NoWord::Refused) => None,
            Err(NoWord::WorkedOut) => {
                let message = format!(
                    "`{}` on an `{}` is fixed when the plan is made: it takes {}, written out in quotes",
                    words::TYPE,
                    words::INPUT,
                    words::TYPE_WORDS.listed("or")
                );
                self.refuse(file, value.span, ids::INPUT_TYPE, message, ids::INPUT_TYPE.remedy());
                None
            }
        }
    }

    /// `autofocus=true` or `autofocus=false` on an `input`: literal boolean only (`input.autofocus`).
    fn input_autofocus(&mut self, file: usize, value: &'a syn::Expr) -> Option<bool> {
        match &value.kind {
            syn::ExprKind::Boolean(flag) => Some(*flag),
            _ => {
                let message = format!(
                    "`{}` on an `{}` is fixed when the plan is made: write `{}` or `{}`",
                    words::AUTOFOCUS,
                    words::INPUT,
                    words::TRUE,
                    words::FALSE
                );
                self.refuse(file, value.span, ids::INPUT_AUTOFOCUS, message, ids::INPUT_AUTOFOCUS.remedy());
                None
            }
        }
    }

    /// `autocomplete="one-time-code"` on an `input`: one of [`primer_plan::field::InputAutocomplete::ALL`].
    fn input_autocomplete(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<primer_plan::field::InputAutocomplete> {
        let mut cx = self.cx(Site::Component(component));
        match self.attribute_word(file, Some(&mut cx), words::AUTOCOMPLETE_WORDS, value) {
            Ok(word) => primer_plan::field::InputAutocomplete::from_word(word),
            Err(NoWord::Refused) => None,
            Err(NoWord::WorkedOut) => {
                let message = format!(
                    "`{}` on an `{}` is fixed when the plan is made: it takes {}, written out in quotes",
                    words::AUTOCOMPLETE,
                    words::INPUT,
                    words::AUTOCOMPLETE_WORDS.listed("or")
                );
                self.refuse(file, value.span, ids::INPUT_AUTOCOMPLETE, message, ids::INPUT_AUTOCOMPLETE.remedy());
                None
            }
        }
    }

    /// `return-key="done"` on an `input`: one of [`primer_plan::field::InputReturnKey::ALL`].
    fn input_return_key(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<primer_plan::field::InputReturnKey> {
        let mut cx = self.cx(Site::Component(component));
        match self.attribute_word(file, Some(&mut cx), words::RETURN_KEY_WORDS, value) {
            Ok(word) => primer_plan::field::InputReturnKey::from_word(word),
            Err(NoWord::Refused) => None,
            Err(NoWord::WorkedOut) => {
                let message = format!(
                    "`{}` on an `{}` is fixed when the plan is made: it takes {}, written out in quotes",
                    words::RETURN_KEY,
                    words::INPUT,
                    words::RETURN_KEY_WORDS.listed("or")
                );
                self.refuse(file, value.span, ids::INPUT_RETURN_KEY, message, ids::INPUT_RETURN_KEY.remedy());
                None
            }
        }
    }

    /// `appearance="platform"` or `appearance="custom"` on a control: literal
    /// quoted keyword only. Unquoted `platform`/`custom` gets an auto-fix
    /// adding quotes; `"none"`, `"auto"`, any other literal, or a worked-out
    /// expression is refused with `control.appearance`.
    fn appearance(&mut self, file: usize, value: &'a syn::Expr) -> Option<Appearance> {
        match &value.kind {
            syn::ExprKind::Text(text) => {
                self.meter.charge(text.len());
                if let Some(appearance) = Appearance::from_word(text) {
                    return Some(appearance);
                }
                if text == "none" {
                    let message = format!(
                        "`{}` has no `\"none\"`: write `{}=\"custom\"` for our engine's control or `{}=\"platform\"` for the platform's own",
                        words::APPEARANCE,
                        words::APPEARANCE,
                        words::APPEARANCE,
                    );
                    self.refuse(
                        file,
                        value.span,
                        ids::CONTROL_APPEARANCE,
                        message,
                        Remedy::written_ways(Written::ControlAppearanceNone, ids::CONTROL_APPEARANCE_NONE_FIX.to_owned(), 2),
                    );
                } else if text == "auto" {
                    let message = format!(
                        "`{}` has no `\"auto\"`: omit `{}=` for the control's default, or write `{}=\"platform\"` or `{}=\"custom\"`",
                        words::APPEARANCE,
                        words::APPEARANCE,
                        words::APPEARANCE,
                        words::APPEARANCE,
                    );
                    self.refuse(
                        file,
                        value.span,
                        ids::CONTROL_APPEARANCE,
                        message,
                        Remedy::written_ways(Written::ControlAppearanceAuto, ids::CONTROL_APPEARANCE_AUTO_FIX.to_owned(), 2),
                    );
                } else {
                    let message = format!(
                        "`{}` takes `\"platform\"` or `\"custom\"`, not `\"{text}\"`",
                        words::APPEARANCE,
                    );
                    self.refuse(file, value.span, ids::CONTROL_APPEARANCE, message, ids::CONTROL_APPEARANCE.remedy());
                }
                None
            }
            syn::ExprKind::None => {
                let message = format!(
                    "`{}` has no `none`: write `{}=\"custom\"` for our engine's control or `{}=\"platform\"` for the platform's own",
                    words::APPEARANCE,
                    words::APPEARANCE,
                    words::APPEARANCE,
                );
                self.refuse(file, value.span, ids::CONTROL_APPEARANCE, message, ids::CONTROL_APPEARANCE.remedy());
                None
            }
            syn::ExprKind::Name(name) => {
                self.meter.charge(name.len());
                if let Some(appearance) = Appearance::from_word(name) {
                    let word = appearance.as_str();
                    let quoted = format!("\"{word}\"");
                    let message = format!("`{}` takes quoted text: write `{}={quoted}`", words::APPEARANCE, words::APPEARANCE);
                    let fix = Remedy::written(Written::ControlAppearanceUnquoted, format!("Put quotes around `{word}`: `{}={quoted}`.", words::APPEARANCE));
                    let write = Some(Edit { at: value.span, text: quoted });
                    self.raise(Raised { write, ..Raised::new(file, value.span, ids::CONTROL_APPEARANCE, message, fix) });
                } else if name == "auto" {
                    let message = format!(
                        "`{}` has no `auto`: omit `{}=` for the control's default, or write `{}=\"platform\"` or `{}=\"custom\"`",
                        words::APPEARANCE,
                        words::APPEARANCE,
                        words::APPEARANCE,
                        words::APPEARANCE,
                    );
                    self.refuse(file, value.span, ids::CONTROL_APPEARANCE, message, ids::CONTROL_APPEARANCE.remedy());
                } else {
                    let message = format!(
                        "`{}` is fixed when the plan is made: it takes `\"platform\"` or `\"custom\"`, written out in quotes",
                        words::APPEARANCE,
                    );
                    self.refuse(file, value.span, ids::CONTROL_APPEARANCE, message, ids::CONTROL_APPEARANCE.remedy());
                }
                None
            }
            _ => {
                let message = format!(
                    "`{}` is fixed when the plan is made: it takes `\"platform\"` or `\"custom\"`, written out in quotes",
                    words::APPEARANCE,
                );
                self.refuse(file, value.span, ids::CONTROL_APPEARANCE, message, ids::CONTROL_APPEARANCE.remedy());
                None
            }
        }
    }

    /// A `number` attribute (`value=`, `min=`, `max=`, `step=`) on a `slider`.
    fn control_number(
        &mut self,
        component: usize,
        file: usize,
        at: Span,
        tag: &str,
        attr_name: &str,
        attr: Option<&'a syn::Attribute>,
        required: bool,
    ) -> Option<Content> {
        let Some(attribute) = attr else {
            if required {
                let message = format!("this `{tag}` has no `{attr_name}=`: give it a `{}`", words::NUMBER);
                self.refuse(file, at, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            }
            return None;
        };
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, &attribute.value, Some(Want::Hint(&Ty::Number)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Number {
            let message = format!("`{attr_name}=` on a `{tag}` takes a `{}`, and this is a `{}`", words::NUMBER, self.show(&expr.ty));
            self.refuse(file, attribute.value.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            return None;
        }
        Some(if self.not_written_out(&expr).is_some() { Content::Bound(expr) } else { Content::Fixed(expr) })
    }

    /// A `string` attribute (`value=`) on a `select` or `option`.
    fn control_string(
        &mut self,
        component: usize,
        file: usize,
        at: Span,
        tag: &str,
        attr_name: &str,
        attr: Option<&'a syn::Attribute>,
    ) -> Option<Content> {
        let Some(attribute) = attr else {
            let message = format!("this `{tag}` has no `{attr_name}=`: give it a `{}`", words::STRING);
            self.refuse(file, at, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            return None;
        };
        let mut cx = self.cx(Site::Component(component));
        let before = self.refusals.len();
        let expr = self.expr(&mut cx, &attribute.value, Some(Want::Hint(&Ty::Text)));
        if self.refusals.len() > before || is_poison(&expr.ty) {
            return None;
        }
        if expr.ty != Ty::Text {
            let message = format!("`{attr_name}=` on a `{tag}` takes a `{}`, and this is a `{}`", words::STRING, self.show(&expr.ty));
            self.refuse(file, attribute.value.span, ids::CONTROL_VALUE, message, ids::CONTROL_VALUE.remedy());
            return None;
        }
        Some(if self.not_written_out(&expr).is_some() { Content::Bound(expr) } else { Content::Fixed(expr) })
    }

    /// Refuses what an `input` holds or is given as words, at `at`
    /// (`input.holds`).
    fn input_holds(&mut self, file: usize, at: Span, what: &str) {
        let message = format!("this `{}` has {what}, and an `{}` shows its `{}`", words::INPUT, words::INPUT, primer_plan::property::words::VALUE);
        self.refuse(file, at, ids::INPUT_HOLDS, message, ids::INPUT_HOLDS.remedy());
    }

    /// Refuses each `input` an element draws something over or holds
    /// inside a press, once every view is checked, so an `input` of a
    /// component a view uses is found through the use ([`Self::inputs_in`]).
    /// A program with no `input` spends nothing here.
    fn islands(&mut self) {
        if !self.inputs {
            return;
        }
        let mut found = Vec::new();
        for info in self.meter.each(&self.components) {
            self.islands_under(info.file, &info.view, &mut found);
        }
        for raised in self.meter.each(found) {
            self.raise(raised);
        }
    }

    /// Refuses each style with a `::placeholder` of its own that elements
    /// take, but no `input` with a `placeholder=` (`placeholder.unused`).
    /// And each `input` whose `class=` choice leaves a side's placeholder
    /// to the color above it, where that color is worked out as the view
    /// runs (`placeholder.chosen`): the color above is found down each
    /// view as the scene's inks find it, from the nearest element above
    /// with a `color`, and nothing passes into a used component or a row.
    fn placeholders(&mut self) {
        let mut found = Vec::new();
        for info in self.meter.each(&self.styles) {
            let Some(part) = self.meter.each(&info.syntax.parts).find(|part| part.doubled && part.name.text == words::PLACEHOLDER) else { continue };
            if info.taken.get() && !info.hinted.get() {
                let message = format!(
                    "no `{}` with a `{}=` takes this style, so its `{}{}` colors nothing",
                    words::INPUT,
                    words::PLACEHOLDER,
                    words::PART_MARK,
                    words::PLACEHOLDER
                );
                found.push(Raised::new(info.file, part.name.span, ids::PLACEHOLDER_UNUSED, message, ids::PLACEHOLDER_UNUSED.remedy()));
            }
        }
        if self.inputs {
            for info in self.meter.each(&self.components) {
                self.hints_under(info.file, &info.view, None, &mut found);
            }
        }
        for raised in self.meter.each(found) {
            self.raise(raised);
        }
    }

    /// [`Self::placeholders`]' walk of `nodes`, of a view in `file`, under
    /// the `color` of the nearest element above them that gives one
    /// (`above`; none at the top of the view).
    fn hints_under(&self, file: usize, nodes: &[ViewNode], above: Option<&AttributeDecl>, found: &mut Vec<Raised>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    // unmetered: an element's attributes, each read once
                    let attribute = |name: &str| element.attributes.iter().find(|attribute| attribute.name.text == name);
                    let leaves_above = attribute(words::PLACEHOLDER_COLOR).is_some_and(|hint| super::look::holds_unset(self.meter, &hint.value));
                    // A color above that the machine works out from what
                    // the view reads, or that a `disabled=` changes: no
                    // constant fades it.
                    let worked = above.is_some_and(|color| color.disabled.is_some() || !matches!(color.value, Shown::Color(_) | Shown::Token(_)));
                    if leaves_above
                        && worked
                        && let Some(at) = element.class
                    {
                        let message = format!(
                            "this `{}=` chooses a style with no `{}{}`, and the text color it leaves to the element above is worked out as the view runs",
                            words::CLASS,
                            words::PART_MARK,
                            words::PLACEHOLDER
                        );
                        found.push(Raised::new(file, at, ids::PLACEHOLDER_CHOSEN, message, ids::PLACEHOLDER_CHOSEN.remedy()));
                    }
                    self.hints_under(file, &element.children, attribute(words::COLOR_PROPERTY).or(above), found);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.hints_under(file, core::slice::from_ref(then.as_ref()), above, found);
                    if let Some(otherwise) = otherwise {
                        self.hints_under(file, core::slice::from_ref(otherwise.as_ref()), above, found);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.hints_under(file, core::slice::from_ref(case.shows.as_ref()), above, found);
                    }
                }
                // Each used component's elements are its own view's; passed
                // children belong to this component's view.
                ViewNode::Use(used) => self.hints_under(file, &used.children, None, found),
                ViewNode::For(row) => {
                    if row.inline {
                        self.hints_under(file, &row.body, None, found);
                    } else {
                        self.hints_under(file, &row.row.children, None, found);
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    /// [`Self::island`] for each element of `nodes`, of a view in `file`,
    /// and below.
    fn islands_under(&self, file: usize, nodes: &[ViewNode], found: &mut Vec<Raised>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    self.island(file, element, found);
                    self.islands_under(file, &element.children, found);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.islands_under(file, core::slice::from_ref(then.as_ref()), found);
                    if let Some(otherwise) = otherwise {
                        self.islands_under(file, core::slice::from_ref(otherwise.as_ref()), found);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.islands_under(file, core::slice::from_ref(case.shows.as_ref()), found);
                    }
                }
                // Each used component's elements are its own view's; passed
                // children belong to this component's view.
                ViewNode::Use(used) => self.islands_under(file, &used.children, found),
                ViewNode::For(row) => {
                    if row.inline {
                        self.islands_under(file, &row.body, found);
                    } else {
                        self.islands_under(file, &row.row.children, found);
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    /// Refuses each platform island an element draws something over in a `stack`
    /// (`island.covered`), and each control (`input`, `toggle`, `slider`,
    /// `select`) held inside a press (`input.in_button`).
    fn island(&self, file: usize, element: &ElementDecl, found: &mut Vec<Raised>) {
        if element.tag.text == words::STACK {
            let mut seen = false;
            for child in self.meter.each(&element.children) {
                if seen {
                    let (at, over) = match child {
                        ViewNode::Element(over) => (over.tag.span, over.tag.text.as_str()),
                        ViewNode::Use(used) => (used.name.span, used.name.text.as_str()),
                        ViewNode::For(row) => (for_word(row.span), words::FOR),
                        ViewNode::If { span, .. } => (along(span.start, count(words::IF)), words::IF),
                        ViewNode::Match { span, .. } => (along(span.start, count(words::MATCH)), words::MATCH),
                        ViewNode::Children { span, .. } => (*span, words::CHILDREN),
                    };
                    let message = format!("this `{over}` is drawn over a platform control written before it in the `{}`", words::STACK);
                    found.push(Raised::new(file, at, ids::ISLAND_COVERED, message, ids::ISLAND_COVERED.remedy()));
                    break;
                }
                seen = self.holds_platform_island(file, child);
            }
        }
        if !(element.read_as_button() || element.press.is_some()) {
            return;
        }
        let mut controls = Vec::new();
        for child in self.meter.each(&element.children) {
            self.controls_in(file, child, None, &mut Vec::new(), &mut controls);
        }
        let tag = element.tag.text.as_str();
        for control in self.meter.each(controls) {
            let Some(through) = control.through else {
                let message = format!("this `{}` is inside a `{tag}` that is pressed", control.tag);
                found.push(Raised::new(control.file, control.at, ids::INPUT_IN_BUTTON, message, ids::INPUT_IN_BUTTON.remedy()));
                continue;
            };
            let article = if matches!(control.tag, "input" | "option") { "an" } else { "a" };
            let message = format!("`{}` holds {article} `{}`, and it is used inside a `{tag}` that is pressed", through.text, control.tag);
            let mut raised = Raised::new(file, through.span, ids::INPUT_IN_BUTTON, message, ids::INPUT_IN_BUTTON.remedy());
            raised.also.push(Seen { file: control.file, at: control.at, note: format!("the `{}` is here", control.tag) });
            found.push(raised);
        }
    }

    /// Refuses `part`, written under `holder` in `file`, when it is no
    /// `::placeholder` (`view.part`), or `holder` is no `input`
    /// (`placeholder.element`), a component's use (`used`) included, whose
    /// message points at the `input` inside it: whether it was refused.
    pub(super) fn part_refused(&mut self, file: usize, part: &syn::StylePart, holder: &str, input: bool, used: bool) -> bool {
        if !part.doubled {
            let message = if words::STYLE_PARTS.contains(&part.name.text.as_str()) { // unmetered: a fixed list of words
                format!("`{}{}` goes in a `{}`, not directly under `{holder}`", words::COLON, part.name.text, words::STYLE)
            } else {
                format!(
                    "`{}{}` is not a part of an element: an element's one `{}` part is an `{}`'s `{}{}`",
                    words::COLON,
                    part.name.text,
                    words::PART_MARK,
                    words::INPUT,
                    words::PART_MARK,
                    words::PLACEHOLDER
                )
            };
            self.refuse(file, part.name.span, ids::VIEW_PART, message, ids::VIEW_PART.remedy());
            return true;
        }
        if part.name.text != words::PLACEHOLDER {
            let message = format!(
                "`{}{}` is not a part of an element: an element's one `{}` part is an `{}`'s `{}{}`",
                words::PART_MARK,
                part.name.text,
                words::PART_MARK,
                words::INPUT,
                words::PART_MARK,
                words::PLACEHOLDER
            );
            self.refuse(file, part.name.span, ids::VIEW_PART, message, super::look::part_remedy(ids::VIEW_PART, &part.name.text));
            return true;
        }
        if !input {
            let message = if used {
                format!("`{holder}` is a component; write the `{}{}` under the `{}` inside it.", words::PART_MARK, words::PLACEHOLDER, words::INPUT)
            } else {
                format!("this `{holder}` has no placeholder: only an `{}` takes a `{}{}` block", words::INPUT, words::PART_MARK, words::PLACEHOLDER)
            };
            self.refuse(file, part.name.span, ids::PLACEHOLDER_ELEMENT, message, ids::PLACEHOLDER_ELEMENT.remedy());
            return true;
        }
        false
    }

    /// Whether `node`, of a view in `file`, is or holds any platform island
    /// (default `input`, or `button`/`toggle`/`slider`/`select` with `appearance="platform"`).
    fn holds_platform_island(&self, file: usize, node: &ViewNode) -> bool {
        let mut used = Vec::new();
        self.platform_island_in(file, node, &mut used)
    }

    fn platform_island_in(&self, _file: usize, node: &ViewNode, used: &mut Vec<usize>) -> bool {
        match node {
            ViewNode::Element(element) => {
                if element.is_platform_island() {
                    return true;
                }
                for child in self.meter.each(&element.children) {
                    if self.platform_island_in(_file, child, used) {
                        return true;
                    }
                }
                false
            }
            ViewNode::If { then, otherwise, .. } => {
                self.platform_island_in(_file, then, used)
                    || otherwise.as_ref().is_some_and(|other| self.platform_island_in(_file, other, used))
            }
            ViewNode::Match { cases, .. } => {
                for case in self.meter.each(cases) {
                    if self.platform_island_in(_file, &case.shows, used) {
                        return true;
                    }
                }
                false
            }
            ViewNode::For(row) if row.inline => {
                for node in self.meter.each(&row.body) {
                    if self.platform_island_in(_file, node, used) {
                        return true;
                    }
                }
                false
            }
            ViewNode::Use(one) | ViewNode::For(ForDecl { row: one, .. }) => {
                let component = one.component.0;
                let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
                self.meter.charge(used.len());
                if !used.contains(&component) && used.len() <= max_depth
                    && let Some(info) = self.components.get(component)
                {
                    used.push(component);
                    for node in self.meter.each(&info.view) {
                        if self.platform_island_in(info.file, node, used) {
                            used.pop();
                            return true;
                        }
                    }
                    used.pop();
                }
                for child in self.meter.each(&one.children) {
                    if self.platform_island_in(_file, child, used) {
                        return true;
                    }
                }
                false
            }
            ViewNode::Children { .. } => false,
        }
    }

    /// Each nestable control (`input`, `toggle`, `slider`, `select`) of `node`,
    /// of a view in `file`, and below, up to an element that is pressed.
    fn controls_in<'v>(&'v self, file: usize, node: &'v ViewNode, through: Option<&'v syn::Name>, used: &mut Vec<usize>, controls: &mut Vec<FieldAt<'v>>) {
        match node {
            ViewNode::Element(element) if element.is_nested_control() => controls.push(FieldAt { file, at: element.tag.span, tag: element.tag.text.as_str(), through }),
            ViewNode::Element(element) if element.read_as_button() || element.press.is_some() => {}
            ViewNode::Element(element) => {
                for child in self.meter.each(&element.children) {
                    self.controls_in(file, child, through, used, controls);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                self.controls_in(file, then, through, used, controls);
                if let Some(otherwise) = otherwise {
                    self.controls_in(file, otherwise, through, used, controls);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in self.meter.each(cases) {
                    self.controls_in(file, &case.shows, through, used, controls);
                }
            }
            ViewNode::For(row) if row.inline => {
                for node in self.meter.each(&row.body) {
                    self.controls_in(file, node, through, used, controls);
                }
            }
            ViewNode::Use(one) | ViewNode::For(ForDecl { row: one, .. }) => {
                let component = one.component.0;
                let max_depth = primer_plan::PlanLimits::for_budget(self.budget).max_view_depth as usize;
                self.meter.charge(used.len());
                if used.contains(&component) || used.len() > max_depth {
                    return;
                }
                let Some(info) = self.components.get(component) else { return };
                used.push(component);
                let through = through.or(Some(&one.name));
                for node in self.meter.each(&info.view) {
                    self.controls_in(info.file, node, through, used, controls);
                }
                used.pop();
                for child in self.meter.each(&one.children) {
                    self.controls_in(file, child, through, used, controls);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }

    /// App-profile (`profile = "app"`) helper for fixed keyword attributes
    /// (`popover`, `command`).
    fn app_keyword_attr(&mut self, file: usize, name: &str, allowed: &[&str], value: &'a syn::Expr) -> Option<String> {
        match &value.kind {
            syn::ExprKind::Text(text) if allowed.contains(&text.as_str()) => Some(text.clone()),
            syn::ExprKind::Text(other) => {
                let message = format!("`{other}` is not valid for `{name}=`: expected one of {}", words::either(allowed));
                self.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                None
            }
            _ => {
                let message = format!("`{name}=` takes one of {} in quotes", words::either(allowed));
                self.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                None
            }
        }
    }

    /// App-profile (`profile = "app"`) helper for fixed non-empty string
    /// attributes (`popovertarget`, `commandfor`).
    fn app_nonempty_string_attr(&mut self, file: usize, name: &str, value: &'a syn::Expr) -> Option<String> {
        match &value.kind {
            syn::ExprKind::Text(text) if !text.trim().is_empty() => Some(text.clone()),
            _ => {
                let message = format!("`{name}=` takes a non-empty element id in quotes");
                self.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                None
            }
        }
    }

    /// App-profile (`profile = "app"`) helper for `hatch="<name>"`.
    fn app_hatch_attr(&mut self, file: usize, value: &'a syn::Expr) -> Option<String> {
        match &value.kind {
            syn::ExprKind::Text(text) if words::app::is_valid_hatch_name(text) => Some(text.clone()),
            _ => {
                let message = format!(
                    "`{}=` takes a lowercase identifier in quotes (letters, digits, `-` or `_`, starting with a letter)",
                    words::app::HATCH
                );
                self.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                None
            }
        }
    }

    /// Refuses a reactive `box-shadow` that mixes `inset` and outer shadows
    /// across reachable conditional branches or `:disabled`.
    fn shadow_inset_consistent(&mut self, file: usize, disabled: Option<&Shown>, attributes: &[AttributeDecl]) {
        for attr in self.meter.each(attributes) {
            if attr.name.text != words::BOX_SHADOW {
                continue;
            }
            let (mut has_inset, mut has_outer) = (false, false);
            let (value, dis) = attr.held(disabled);
            scan_shadow_kinds(value, &mut has_inset, &mut has_outer);
            if let Some((_, dis)) = dis {
                scan_shadow_kinds(dis, &mut has_inset, &mut has_outer);
            }
            if has_inset && has_outer {
                let message = "a reactive `box-shadow` cannot mix `inset` and outer shadows across branches".to_string();
                self.refuse(file, attr.span, ids::STYLE_SHADOW, message, ids::STYLE_SHADOW.remedy());
            }
        }
    }

    /// App-profile (`profile = "app"`) helper for `data-*` attributes and
    /// host-module custom props (`string`, `number`, `boolean`, or enum).
    fn app_data_attr(&mut self, component: usize, file: usize, attribute: &'a syn::Attribute) -> Option<out::AppDataAttr> {
        use primer_plan::property::{ValueKind, app_keys};
        let mut cx = self.cx(Site::Component(component));
        let expr = self.expr(&mut cx, &attribute.value, None);
        if is_poison(&expr.ty) {
            return None;
        }
        let (kind, kind_tag, expr) = match &expr.ty {
            Ty::Text => (ValueKind::Text, app_keys::DATA_ATTR_KIND_STRING, expr),
            // Encode numbers via ValueKind::Text so full f64 precision is preserved
            // instead of narrowing through EngineValue::Number(f32).
            Ty::Number => (ValueKind::Text, app_keys::DATA_ATTR_KIND_NUMBER, expr),
            Ty::Boolean => (ValueKind::Bool, app_keys::DATA_ATTR_KIND_BOOL, expr),
            Ty::Enum(_) => (
                ValueKind::Text,
                app_keys::DATA_ATTR_KIND_STRING,
                out::Expr { span: expr.span, ty: Ty::Text, kind: out::ExprKind::As(Box::new(expr)) },
            ),
            other => {
                let shown = self.show(other);
                let message = format!(
                    "`{}=` takes a `string`, `number`, `boolean`, or enum value, and this is `{shown}`",
                    attribute.name.text
                );
                self.refuse(file, attribute.value.span, ids::TYPE_MISMATCH, message, ids::TYPE_MISMATCH.remedy());
                return None;
            }
        };
        let value = if self.not_written_out(&expr).is_some() {
            Shown::Bound(expr)
        } else {
            Shown::Fixed(expr)
        };
        let binding_key = format!("$app:{}", attribute.name.text);
        self.meter.charge(binding_key.len());
        Some(out::AppDataAttr {
            span: attribute.span,
            name: attribute.name.clone(),
            binding_key,
            kind,
            kind_tag,
            value,
        })
    }

    /// Checks a declared prop on an external-library host widget against its
    /// declared Primer type (`expected_ty`), using `Want::Need` + `fits_value`
    /// + `turned` so plain values lift cleanly into `option<T>` props, enums
    /// widen to `string` or wider enums, and `none`/`[]`/compound values infer
    /// cleanly (encoding compound/optional values via `DATA_ATTR_KIND_VALUE`).
    fn library_widget_prop_attr(
        &mut self,
        component: usize,
        tag_file: usize,
        tag_name: &'a str,
        prop_name: &'a syn::Name,
        attribute: &'a syn::Attribute,
        expected_ty: &Ty,
    ) -> Option<out::AppDataAttr> {
        use primer_plan::property::{ValueKind, app_keys};
        let mut cx = self.cx(Site::Component(component));
        let expected = Expected::declared(
            super::expected::Set::Prop { component: tag_name },
            tag_file,
            prop_name,
        );
        let got = self.used(
            &mut cx,
            &attribute.value,
            Some(Want::new(expected_ty, expected)),
            super::types::Use::Value,
        );
        if is_poison(&got.ty) || is_poison(expected_ty) {
            return None;
        }
        if !self.fit(&cx, expected_ty, &got, Some(&attribute.value), &expected) {
            return None;
        }
        let expr = super::expr::turned(expected_ty, got);
        let (kind, kind_tag, expr, force_bound) = match &expr.ty {
            Ty::Text => (ValueKind::Text, app_keys::DATA_ATTR_KIND_STRING, expr, false),
            Ty::Number => (ValueKind::Text, app_keys::DATA_ATTR_KIND_NUMBER, expr, false),
            Ty::Boolean => (ValueKind::Bool, app_keys::DATA_ATTR_KIND_BOOL, expr, false),
            Ty::Enum(_) => (
                ValueKind::Text,
                app_keys::DATA_ATTR_KIND_STRING,
                out::Expr {
                    span: expr.span,
                    ty: Ty::Text,
                    kind: out::ExprKind::As(Box::new(expr)),
                },
                false,
            ),
            _ => (ValueKind::Text, app_keys::DATA_ATTR_KIND_VALUE, expr, true),
        };
        let value = if force_bound || self.not_written_out(&expr).is_some() {
            Shown::Bound(expr)
        } else {
            Shown::Fixed(expr)
        };
        let binding_key = format!("$app:{}", attribute.name.text);
        self.meter.charge(binding_key.len());
        Some(out::AppDataAttr {
            span: attribute.span,
            name: attribute.name.clone(),
            binding_key,
            kind,
            kind_tag,
            value,
        })
    }

    /// App-profile helper for desktop and host-module event attributes that
    /// invoke an action with either 0 runtime payload args or 1 trailing typed
    /// payload arg (`payload_ty`).
    fn app_event(
        &mut self,
        component: usize,
        attr_span: Span,
        attr_name: &'static str,
        plan_event: &'static str,
        payload_ty: Option<Ty>,
        value: &'a syn::Expr,
    ) -> Option<out::AppEventDecl> {
        let single = payload_ty.map(|ty| [ty]);
        let payload_tys: &[Ty] = single.as_ref().map_or(&[], |arr| arr.as_slice());
        self.app_event_many(component, attr_span, attr_name, plan_event, payload_tys, value)
    }

    /// Generalized host-module / library-widget event helper supporting 0, 1,
    /// or `N` trailing typed runtime payload parameters.
    fn app_event_many(
        &mut self,
        component: usize,
        attr_span: Span,
        attr_name: &str,
        plan_event: &str,
        payload_tys: &[Ty],
        value: &'a syn::Expr,
    ) -> Option<out::AppEventDecl> {
        let mut cx = self.later(Site::Component(component));
        let file = self.site_file(Site::Component(component));
        let span = value.span;
        let (name, arguments) = called(value).unwrap_or(("", &[]));
        if self.refuse_spread_arguments(file, arguments, &format!("`{name}`")) {
            return None;
        }
        let payload_len = payload_tys.len();
        match self.runnable(&cx, value, true, true, super::flow::Offer::Press(component))? {
            Runnable::Request(_) => None,
            Runnable::Action(action) => {
                let count = self.receive_count(Some(component), action);
                let takes_trailing = payload_len > 0
                    && arguments.len().saturating_add(payload_len) == count;
                if takes_trailing {
                    for offset in self.meter.each(0..payload_len) {
                        let Some(want) = payload_tys.get(offset) else { continue };
                        let actual = self.receive(
                            Some(component),
                            action,
                            arguments.len().saturating_add(offset),
                        );
                        if actual != *want && !is_poison(&actual) && !is_poison(want) {
                            let message = format!(
                                "`{attr_name}=` passes a `{}` at payload position {}, and `{name}` takes a `{}` there",
                                self.show(want),
                                offset.saturating_add(1),
                                self.show(&actual)
                            );
                            self.refuse(file, span, ids::EVENT_ACTION, message, ids::EVENT_ACTION.remedy());
                            return None;
                        }
                    }
                }
                let payload_count = if takes_trailing { payload_len } else { 0 };
                let expected_count = count.saturating_sub(payload_count);
                let arguments = self.in_order(&mut cx, span, name, arguments, expected_count, move |checker: &Self, index| {
                    (checker.receive(Some(component), action, index), checker.receives_why(Some(component), action, index))
                });
                Some(out::AppEventDecl {
                    span: attr_span,
                    attr_name: attr_name.to_owned(),
                    event: plan_event.to_owned(),
                    press: Press::Action { span, action, arguments },
                    payload_count,
                })
            }
            Runnable::Prop(prop) => {
                let takes = self.prop_takes(&cx, name, span, prop)?;
                let count = takes.len();
                let takes_trailing = payload_len > 0
                    && arguments.len().saturating_add(payload_len) == count;
                if takes_trailing {
                    for offset in self.meter.each(0..payload_len) {
                        let Some(want) = payload_tys.get(offset) else { continue };
                        if let Some(actual) = takes.get(arguments.len().saturating_add(offset))
                            && actual != want
                            && !is_poison(actual)
                            && !is_poison(want)
                        {
                            let message = format!(
                                "`{attr_name}=` passes a `{}` at payload position {}, and `{name}` takes a `{}` there",
                                self.show(want),
                                offset.saturating_add(1),
                                self.show(actual)
                            );
                            self.refuse(file, span, ids::EVENT_ACTION, message, ids::EVENT_ACTION.remedy());
                            return None;
                        }
                    }
                }
                let payload_count = if takes_trailing { payload_len } else { 0 };
                let expected_count = count.saturating_sub(payload_count);
                let expected = self.action_prop_why(Some(component), prop);
                let arguments = self.in_order(&mut cx, span, name, arguments, expected_count, move |_: &Self, index| {
                    (takes.get(index).cloned().unwrap_or_else(poison), expected)
                });
                Some(out::AppEventDecl {
                    span: attr_span,
                    attr_name: attr_name.to_owned(),
                    event: plan_event.to_owned(),
                    press: Press::Prop { span, prop, arguments },
                    payload_count,
                })
            }
        }
    }

    pub(super) fn press(&mut self, component: usize, value: &'a syn::Expr) -> Option<Press> {
        let mut cx = self.later(Site::Component(component));
        let span = value.span;
        let (name, arguments) = called(value).unwrap_or(("", &[]));
        match self.runnable(&cx, value, true, true, super::flow::Offer::Press(component))? {
            // A request is the root's to make, refused by `runnable`.
            Runnable::Request(_) => None,
            Runnable::Action(action) => {
                let count = self.receive_count(Some(component), action);
                let arguments =
                    self.in_order(&mut cx, span, name, arguments, count, move |checker: &Self, index| {
                        (checker.receive(Some(component), action, index), checker.receives_why(Some(component), action, index))
                    });
                Some(Press::Action { span, action, arguments })
            }
            Runnable::Prop(prop) => {
                let takes = self.prop_takes(&cx, name, span, prop)?;
                let count = takes.len();
                let expected = self.action_prop_why(Some(component), prop);
                let arguments =
                    self.in_order(&mut cx, span, name, arguments, count, move |_: &Self, index| {
                        (takes.get(index).cloned().unwrap_or_else(poison), expected)
                    });
                Some(Press::Prop { span, prop, arguments })
            }
        }
    }
}

/// How many values `change=` writes for what it runs, which takes `count`
/// values, `last` the last: all but that one, when it matches `kind`.
/// `runnable` refused any other ([`Checker::change_verdict`]).
fn event_value(last: Option<&Ty>, count: usize, kind: ChangeKind) -> Option<usize> {
    let matches = match kind {
        ChangeKind::Text => matches!(last, Some(Ty::Text)),
        ChangeKind::Bool => matches!(last, Some(Ty::Boolean)),
        ChangeKind::Number => matches!(last, Some(Ty::Number)),
    };
    matches.then(|| count.saturating_sub(1))
}

fn video_seconds_value(last: Option<&Ty>, count: usize) -> Option<usize> {
    matches!(last, Some(Ty::Number)).then(|| count.saturating_sub(1))
}

fn const_number(expr: &out::Expr) -> Option<f64> {
    match &expr.kind {
        out::ExprKind::Number(n) => Some(*n),
        out::ExprKind::Negative(operand) => match operand.kind {
            out::ExprKind::Number(n) => Some(-n),
            _ => None,
        },
        _ => None,
    }
}

fn scan_shadow_kinds(shown: &Shown, has_inset: &mut bool, has_outer: &mut bool) {
    match shown {
        Shown::Shadow(colors) => {
            if colors.light != primer_plan::property::shadow::NONE {
                *has_outer = true;
            }
        }
        Shown::InsetShadow(colors) => {
            if colors.light != primer_plan::property::shadow::NONE {
                *has_inset = true;
            }
        }
        Shown::Chosen { then, otherwise, .. } => {
            scan_shadow_kinds(then, has_inset, has_outer);
            scan_shadow_kinds(otherwise, has_inset, has_outer);
        }
        _ => {}
    }
}

/// The bit of `role` in a set of roles ([`crate::checked::ElementDecl::roles`]):
/// its position in [`words::ROLE_WORDS`].
fn role_bit(role: &str) -> u32 {
    words::ROLE_WORDS.position(role).map_or(0, |at| 1 << at)
}

/// Whether `role` goes on `tag`: `radio` on a `button`, and every other
/// role on a container.
fn goes(tag: &str, role: &str) -> bool {
    match role {
        words::RADIO => tag == words::BUTTON,
        _ => words::CONTAINERS.contains(&tag), // unmetered: a fixed list of words
    }
}

/// Where `role` goes, for a message.
fn goes_on(role: &str) -> String {
    match role {
        words::RADIO => format!("`{}` goes on a `{}`", words::ROLE_WORDS.written(role), words::BUTTON),
        _ => format!("`{}` goes on a container, {}", words::ROLE_WORDS.written(role), words::either(words::CONTAINERS)),
    }
}

/// Cached analysis and validated audio processor script dependencies for one
/// `canvas` `.luau` script file.
pub(super) struct CachedCanvasScript {
    analysis: Rc<crate::luau::ScriptAnalysis>,
    audio_processors: Arc<[String]>,
}

/// The loaded script analysis for one `canvas` element, sharing the cached
/// [`ScriptAnalysis`] by `Rc`.
struct CanvasLoaded {
    script: String,
    analysis: Rc<crate::luau::ScriptAnalysis>,
    audio_processors: Arc<[String]>,
}

/// Cached analysis and validated static asset lists for one `scene3d` `.luau`
/// script file.
pub(super) struct CachedScene3dScript {
    analysis: Rc<crate::luau::Scene3dAnalysis>,
    models: Arc<[String]>,
    materials: Arc<[String]>,
    images: Vec<Picture>,
    audio: Arc<[String]>,
    audio_processors: Arc<[String]>,
}

/// The loaded script analysis for one `scene3d` element.
struct Scene3dLoaded {
    script: String,
    cached: Rc<CachedScene3dScript>,
}

fn parse_scene3d_environment_word(text: &str) -> Option<u32> {
    match text.trim().to_ascii_lowercase().as_str() {
        "studio" => Some(0),
        "warm" => Some(1),
        "cool" => Some(2),
        "dark" => Some(3),
        "sunset" => Some(4),
        "neon" => Some(5),
        _ => None,
    }
}

/// The loaded WGSL analysis for one `shader`, `shader-effect`, or `shader-paint`.
struct ShaderLoaded {
    path: String,
    analysis: Rc<crate::wgsl::WgslAnalysis>,
}

/// One matched attribute on a declarative shader tag: either a reflected
/// `struct Inputs` field or a Group 1 `texture_2d` slot.
enum MatchedShaderInput {
    Uniform(crate::wgsl::WgslInput),
    Texture(String),
}

/// The tag of the first `image`, `symbol`, `svg`, `canvas`, `shader`, or
/// `model3d` among `nodes` and beneath them, on either side of an `if`,
/// outside any button among them, which is named on its own: a picture whose
/// `label` names the button above.
fn picture_tag<'n>(meter: &Meter, nodes: &'n [ViewNode]) -> Option<&'n str> {
    meter.each(nodes).find_map(|node| match node {
        ViewNode::Element(element)
            if element.tag.text == words::IMAGE
                || element.tag.text == words::SYMBOL
                || element.tag.text == words::SVG
                || element.tag.text == crate::library::CANVAS
                || element.tag.text == crate::library::SHADER
                || element.tag.text == crate::library::MODEL3D
                || element.tag.text == crate::library::SCENE3D =>
        {
            Some(element.tag.text.as_str())
        }
        ViewNode::Element(element) if !element.read_as_button() => picture_tag(meter, &element.children),
        ViewNode::If { then, otherwise, .. } => picture_tag(meter, core::slice::from_ref(then.as_ref()))
            .or_else(|| otherwise.as_deref().and_then(|side| picture_tag(meter, core::slice::from_ref(side)))),
        ViewNode::Match { cases, .. } => meter.each(cases).find_map(|case| picture_tag(meter, core::slice::from_ref(case.shows.as_ref()))),
        _ => None,
    })
}

/// What an `image` element resolved to: an explicit empty placeholder
/// (`image ""`), a static file/media picture, two or more publish-time media
/// pictures selected at run time, or a runtime `string` asset address bound on
/// the command route (`ValueKind::ImageAsset`).
enum CheckedPicture {
    Placeholder,
    One((String, u32, u32)),
    Choices(out::Expr, Vec<(String, u32, u32)>),
    Runtime(out::Expr),
}

/// Where the word `for` is written on a `for` line that starts at `span`.
pub(super) fn for_word(span: Span) -> Span {
    along(span.start, count(words::FOR))
}

/// Where the first word of a line of a view is written, and that word as
/// a refusal names it: an element's tag, `if` or `for`.
pub(super) fn node_word(node: &syn::Node) -> (Span, &str) {
    match node {
        syn::Node::Element(element) => (element.tag.span, element.tag.text.as_str()),
        syn::Node::If { span, .. } | syn::Node::IfCase { span, .. } => (along(span.start, count(words::IF)), words::IF),
        syn::Node::For { span, .. } => (for_word(*span), words::FOR),
        syn::Node::Match { span, .. } => (along(span.start, count(words::MATCH)), words::MATCH),
    }
}

/// True when `parent` is a CSS shorthand family that covers `child` (or equals it).
fn motion_prop_covers(parent: &str, child: &str) -> bool {
    if parent == child || parent == words::ALL_PROPERTIES {
        return true;
    }
    match parent {
        "transform" => matches!(child, "translate" | "scale" | "rotate" | "x" | "y"),
        "padding" => matches!(child, "padding-top" | "padding-right" | "padding-bottom" | "padding-left" | "padding-inline" | "padding-block"),
        "padding-inline" => matches!(child, "padding-left" | "padding-right"),
        "padding-block" => matches!(child, "padding-top" | "padding-bottom"),
        "margin" => matches!(child, "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "margin-inline" | "margin-block"),
        "margin-inline" => matches!(child, "margin-left" | "margin-right"),
        "margin-block" => matches!(child, "margin-top" | "margin-bottom"),
        "border-radius" => matches!(child, "border-top-left-radius" | "border-top-right-radius" | "border-bottom-right-radius" | "border-bottom-left-radius"),
        "border-width" => matches!(child, "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width"),
        "border-color" => matches!(child, "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color"),
        "border" => matches!(
            child,
            "border-width"
                | "border-color"
                | "border-top"
                | "border-right"
                | "border-bottom"
                | "border-left"
                | "border-top-width"
                | "border-right-width"
                | "border-bottom-width"
                | "border-left-width"
                | "border-top-color"
                | "border-right-color"
                | "border-bottom-color"
                | "border-left-color"
        ),
        "border-top" => matches!(child, "border-top-width" | "border-top-color"),
        "border-right" => matches!(child, "border-right-width" | "border-right-color"),
        "border-bottom" => matches!(child, "border-bottom-width" | "border-bottom-color"),
        "border-left" => matches!(child, "border-left-width" | "border-left-color"),
        "gap" => matches!(child, "row-gap" | "column-gap"),
        "inset" => matches!(child, "top" | "right" | "bottom" | "left"),
        _ => false,
    }
}

pub(super) fn motion_props_overlap(a: &str, b: &str) -> bool {
    motion_prop_covers(a, b) || motion_prop_covers(b, a)
}

impl<'a> Checker<'a> {
    /// `motion.two_writers`: checks every element across all `transition=`
    /// attributes, own `animation=`, own `-primer-enter-animation=`, and
    /// joined headings / `animator` states (`element.joins`).
    pub(super) fn check_motion_two_writers(&mut self) {
        let mut issues: Vec<(usize, Span, String)> = Vec::new();
        for info in self.meter.each(&self.components) {
            self.collect_motion_two_writers(info.file, &info.view, &mut issues);
        }
        for (file, span, message) in self.meter.each(issues) {
            self.refuse(file, span, ids::MOTION_TWO_WRITERS, message, ids::MOTION_TWO_WRITERS.remedy());
        }
    }

    fn collect_motion_two_writers(&self, file: usize, nodes: &[ViewNode], issues: &mut Vec<(usize, Span, String)>) {
        for node in self.meter.each(nodes) {
            match node {
                ViewNode::Element(element) => {
                    // Collect every transitioned property across all `transition=` attributes.
                    let mut trans_props: Vec<(Span, &str)> = Vec::new();
                    for attr in self.meter.each(&element.attributes) {
                        if attr.name.text == words::TRANSITION
                            && let Shown::Transition(eased_list) = &attr.value
                        {
                            for eased in self.meter.each(eased_list) {
                                trans_props.push((attr.span, eased.property.as_str()));
                            }
                        }
                    }
                    if !trans_props.is_empty() {
                        // Own `animation=` and `-primer-enter-animation=`.
                        for (writer_name, anim_opt) in self.meter.each([
                            (words::ANIMATION, element.animation.as_ref()),
                            (words::ENTER_ANIMATION, element.enter_animation.as_ref()),
                        ]) {
                            if let Some(anim) = anim_opt {
                                let keyed = self.keyed_properties(anim);
                                if let Some(prop) = self.meter.each(&keyed).find(|p| {
                                    self.meter.each(&trans_props).any(|&(_, tp)| motion_props_overlap(tp, p.as_str()))
                                }) {
                                    issues.push((
                                        file,
                                        anim.span,
                                        format!(
                                            "`{prop}` is driven by both `{}=` and `{writer_name}=` on this element: a property has one motion writer",
                                            words::TRANSITION,
                                        ),
                                    ));
                                }
                            }
                        }
                        // Joined headings from parent `animation=` or `animator` states.
                        let mut reported_join_props: crate::hashed::HashSet<String> = crate::hashed::HashSet::new();
                        for join in self.meter.each(&element.joins) {
                            let keyed = self.keyed_properties(join);
                            for prop in self.meter.each(&keyed) {
                                if let Some(&(trans_span, _)) = self.meter.each(&trans_props).find(|&&(_, tp)| motion_props_overlap(tp, prop.as_str()))
                                    && reported_join_props.insert(prop.clone())
                                {
                                    let writer = if join.state.is_some() { words::ANIMATOR } else { words::ANIMATION };
                                    issues.push((
                                        file,
                                        trans_span,
                                        format!(
                                            "`{prop}` is driven by both `{}=` and `{writer}` on this element: a property has one motion writer",
                                            words::TRANSITION,
                                        ),
                                    ));
                                }
                            }
                        }
                        // Co-authored CSS box keys on graphics animations (`<shader>`, `<model3d>`, `<scene3d>`).
                        for gjoin in self.meter.each(&element.graphics_keys) {
                            if gjoin.animation.exit {
                                continue;
                            }
                            for frame in self.meter.each(&gjoin.box_frames) {
                                for key in self.meter.each(&frame.keys) {
                                    let prop = &key.property;
                                    if let Some(&(trans_span, _)) = self.meter.each(&trans_props).find(|&&(_, tp)| motion_props_overlap(tp, prop.as_str()))
                                        && reported_join_props.insert(prop.clone())
                                    {
                                        let writer = if gjoin.animation.state.is_some() { words::ANIMATOR } else { words::ANIMATION };
                                        issues.push((
                                            file,
                                            if gjoin.own { gjoin.animation.span } else { trans_span },
                                            format!(
                                                "`{prop}` is driven by both `{}=` and `{writer}` on this element: a property has one motion writer",
                                                words::TRANSITION,
                                            ),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    // `animation=` vs `-primer-enter-animation=` on the same element.
                    if let (Some(anim), Some(enter_anim)) = (element.animation.as_ref(), element.enter_animation.as_ref()) {
                        let anim_props = self.keyed_properties(anim);
                        let enter_props = self.keyed_properties(enter_anim);
                        if let Some(prop) = self.meter.each(&enter_props).find(|ep| {
                            self.meter.each(&anim_props).any(|ap| motion_props_overlap(ap.as_str(), ep.as_str()))
                        }) {
                            issues.push((
                                file,
                                enter_anim.span,
                                format!(
                                    "`{prop}` is driven by both `{}=` and `{}=` on this element: a property has one motion writer",
                                    words::ANIMATION,
                                    words::ENTER_ANIMATION,
                                ),
                            ));
                        }
                    }
                    self.collect_motion_two_writers(file, &element.children, issues);
                }
                ViewNode::If { then, otherwise, .. } => {
                    self.collect_motion_two_writers(file, core::slice::from_ref(then.as_ref()), issues);
                    if let Some(otherwise) = otherwise {
                        self.collect_motion_two_writers(file, core::slice::from_ref(otherwise.as_ref()), issues);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.collect_motion_two_writers(file, core::slice::from_ref(case.shows.as_ref()), issues);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        self.collect_motion_two_writers(file, &row.body, issues);
                    }
                }
                ViewNode::Use(u) => {
                    self.collect_motion_two_writers(file, &u.children, issues);
                }
                ViewNode::Children { .. } => {}
            }
        }
    }
}
