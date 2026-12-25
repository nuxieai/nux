//! `unused.component`: a non-root, non-library, non-recording, non-exported
//! component that no reachable route, component view, `canvas` component input,
//! or `preview` block mounts.
//!
//! Also computes live vs dead inline `svg` metrics across Experience components
//! so legitimately mounted SVGs are never misclassified as dead code while
//! orphaned fallback SVG components are surfaced clearly.

use std::borrow::Cow;
use std::collections::BTreeSet;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{CanvasInputValue, Checked, ComponentDecl, ViewNode};
use crate::refusals::{File, Mark};

/// One non-root, non-library, non-recording, non-exported component that is
/// never mounted by any reachable route, component view, `canvas` input, or
/// `preview` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedComponent {
    pub name: String,
    /// File path (without `.pr`, matching refusal/warning file names).
    pub file: String,
    pub line: u32,
    /// Number of inline `svg` elements inside this dead component's view.
    pub svg_count: usize,
    /// Total source bytes of inline `svg` elements inside this dead component's view.
    pub svg_bytes: usize,
}

/// Live (reachable) vs dead (unreferenced component) inline `svg` counts and
/// source byte totals across non-library Experience components.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SvgMetrics {
    pub live_count: usize,
    pub live_bytes: usize,
    pub dead_count: usize,
    pub dead_bytes: usize,
}

impl SvgMetrics {
    /// Whether the Experience holds no inline `svg` elements at all.
    pub fn is_empty(self) -> bool {
        self.live_count == 0 && self.dead_count == 0
    }
}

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
      button press=close
        text \"Close\"

component UnusedBadge
  view
    text \"Old\"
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
      UnusedBadge()
      button press=close
        text \"Close\"

component UnusedBadge
  view
    text \"Old\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "unused.component",
    rule: "A component that no reachable route, component view, `canvas` input, or `preview` mounts is dead code.",
    fix: "Mount the component from a reachable view, export it with `export component`, or remove the unused declaration.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "UnusedBadge", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Computes the set of reachable component indices starting from entry roots:
/// `program.root`, recording components, explicitly exported components,
/// library components, and `preview` targets.
fn reachable_components(program: &Checked, meter: &Meter) -> BTreeSet<usize> {
    let mut reachable: BTreeSet<usize> = BTreeSet::new();
    let mut work: Vec<usize> = Vec::new();
    let push = |idx: usize, reachable: &mut BTreeSet<usize>, work: &mut Vec<usize>| {
        if idx < program.components.len() && reachable.insert(idx) {
            work.push(idx);
        }
    };

    push(program.root.0, &mut reachable, &mut work);
    for (idx, component) in meter.each(program.components.iter().enumerate()) {
        let is_library = program
            .files
            .get(component.file.0)
            .is_some_and(crate::checked::SourceFile::is_library);
        if component.root
            || component.is_recording()
            || component.explicitly_exported
            || component.slot_fill.is_some()
            || is_library
        {
            push(idx, &mut reachable, &mut work);
        }
    }
    for preview in meter.each(&program.previews) {
        push(preview.component.0, &mut reachable, &mut work);
    }

    while let Some(comp_idx) = work.pop() {
        if !meter.charge(1) {
            break;
        }
        let Some(component) = program.components.get(comp_idx) else {
            continue;
        };
        if let Some(router) = &component.router {
            for route in meter.each(&router.routes) {
                push(route.component.0, &mut reachable, &mut work);
            }
        }
        let mut nodes: Vec<&ViewNode> = Vec::new();
        for node in meter.each(component.view.iter().rev()) {
            nodes.push(node);
        }
        while let Some(node) = nodes.pop() {
            if !meter.charge(1) {
                return reachable;
            }
            match node {
                ViewNode::Element(element) => {
                    if let Some(canvas) = &element.canvas {
                        for input in meter.each(&canvas.inputs) {
                            if let CanvasInputValue::Component(id) = input.value {
                                push(id.0, &mut reachable, &mut work);
                            }
                        }
                    }
                    for child in meter.each(element.children.iter().rev()) {
                        nodes.push(child);
                    }
                }
                ViewNode::Use(used) => {
                    push(used.component.0, &mut reachable, &mut work);
                    if let Some((fill_id, _)) = &used.slot_fill {
                        push(fill_id.0, &mut reachable, &mut work);
                    }
                    if let Some(target_id) = used.slot_target {
                        push(target_id.0, &mut reachable, &mut work);
                    }
                    for child in meter.each(used.children.iter().rev()) {
                        nodes.push(child);
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        for child in meter.each(row.body.iter().rev()) {
                            nodes.push(child);
                        }
                    } else {
                        push(row.row.component.0, &mut reachable, &mut work);
                        if let Some((fill_id, _)) = &row.row.slot_fill {
                            push(fill_id.0, &mut reachable, &mut work);
                        }
                        if let Some(target_id) = row.row.slot_target {
                            push(target_id.0, &mut reachable, &mut work);
                        }
                        for child in meter.each(row.row.children.iter().rev()) {
                            nodes.push(child);
                        }
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    if let Some(other) = otherwise {
                        nodes.push(other);
                    }
                    nodes.push(then);
                }
                ViewNode::Match { cases, .. } => {
                    for case in meter.each(cases.iter().rev()) {
                        nodes.push(&case.shows);
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    reachable
}

/// Counts inline `svg` elements (and, when `source` is given, their source byte
/// totals) in `component.view`.
fn component_svg_stats(component: &ComponentDecl, source: Option<&str>, meter: &Meter) -> (usize, usize) {
    let mut count = 0usize;
    let mut bytes = 0usize;
    let mut nodes: Vec<&ViewNode> = Vec::new();
    for node in meter.each(component.view.iter().rev()) {
        nodes.push(node);
    }
    while let Some(node) = nodes.pop() {
        if !meter.charge(1) {
            break;
        }
        match node {
            ViewNode::Element(element) => {
                if element.svg.is_some() {
                    count = count.saturating_add(1);
                    if let Some(text) = source
                        && let Some((start, end)) = crate::byte_range(text, element.span)
                    {
                        bytes = bytes.saturating_add(end.saturating_sub(start));
                    }
                }
                for child in meter.each(element.children.iter().rev()) {
                    nodes.push(child);
                }
            }
            ViewNode::Use(used) => {
                for child in meter.each(used.children.iter().rev()) {
                    nodes.push(child);
                }
            }
            ViewNode::For(row) => {
                for child in meter.each(row.row.children.iter().rev()) {
                    nodes.push(child);
                }
                for child in meter.each(row.body.iter().rev()) {
                    nodes.push(child);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                if let Some(other) = otherwise {
                    nodes.push(other);
                }
                nodes.push(then);
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases.iter().rev()) {
                    nodes.push(&case.shows);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
    (count, bytes)
}

/// Computes the complete uncapped list of unused components and live vs dead
/// inline `svg` metrics across all non-library components of `program`.
pub(crate) fn analyze_components(
    program: &Checked,
    files: &[(&str, &str)],
    meter: &Meter,
) -> (Vec<UnusedComponent>, SvgMetrics) {
    let reachable = reachable_components(program, meter);
    let mut unused = Vec::new();
    let mut metrics = SvgMetrics::default();

    for (idx, component) in meter.each(program.components.iter().enumerate()) {
        if component.slot_fill.is_some() {
            continue;
        }
        let Some(file_info) = program.files.get(component.file.0) else {
            continue;
        };
        if file_info.is_library() {
            continue;
        }
        let source = crate::render::source(files, file_info.path.as_str());
        let (svg_count, svg_bytes) = component_svg_stats(component, source, meter);
        if reachable.contains(&idx) {
            metrics.live_count = metrics.live_count.saturating_add(svg_count);
            metrics.live_bytes = metrics.live_bytes.saturating_add(svg_bytes);
        } else {
            metrics.dead_count = metrics.dead_count.saturating_add(svg_count);
            metrics.dead_bytes = metrics.dead_bytes.saturating_add(svg_bytes);
            if !meter.charge(component.name.text.len().saturating_add(file_info.path.len()).max(1)) {
                break;
            }
            unused.push(UnusedComponent {
                name: component.name.text.clone(),
                file: file_info.path.clone(),
                line: component.name.span.start.line,
                svg_count,
                svg_bytes,
            });
        }
    }

    if meter.charge(unused.len().max(1)) {
        unused.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    (unused, metrics)
}

/// Finds every unreferenced non-root, non-library, non-recording, non-exported
/// component in `program`.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let reachable = reachable_components(program, meter);
    let mut out = Vec::new();

    for (idx, component) in meter.each(program.components.iter().enumerate()) {
        if reachable.contains(&idx) || component.slot_fill.is_some() {
            continue;
        }
        if program
            .files
            .get(component.file.0)
            .is_some_and(crate::checked::SourceFile::is_library)
        {
            continue;
        }
        let (svg_count, _) = component_svg_stats(component, None, meter);
        let message = match svg_count {
            0 => format!(
                "`{}` is never mounted by any reachable route, component, or preview.",
                component.name.text
            ),
            1 => format!(
                "`{}` is never mounted by any reachable route, component, or preview (contains 1 unused inline `svg`).",
                component.name.text
            ),
            count => format!(
                "`{}` is never mounted by any reachable route, component, or preview (contains {count} unused inline `svg` elements).",
                component.name.text
            ),
        };
        let fix = format!(
            "Mount `{}` from a reachable view, export it with `export component {}`, or remove the unused declaration.",
            component.name.text, component.name.text
        );
        if !meter.charge(message.len().saturating_add(fix.len())) {
            break;
        }
        out.push(Warned {
            file: component.file.0,
            at: component.name.span,
            kind: KIND,
            message,
            fix: Cow::Owned(fix),
            write: None,
            also: Vec::new(),
        });
    }

    out
}
