//! `exit-animation.placement`: a `keyframes` block named by
//! `-primer-exit-animation=` keys a property that only places a box among its
//! neighbors (margins, insets, flex/grid placement, self alignment). A leaving
//! box is out of layout, so those keys do nothing while it leaves; `translate`
//! moves it instead (D30).

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Animation, Checked, FrameDecl, ViewNode};
use crate::refusals::{File, Mark, Seen};
use crate::syntax::Span;

const WARNED: &str = "\
routes nav
  home \"/\"

event client started()

keyframes slide_margin
  0% opacity=1
  100% margin-top=24 opacity=0

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state open = true
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=\"slide_margin 200ms ease-in\"
      button press=close
        text \"Close\"
";

const QUIET: &str = "\
routes nav
  home \"/\"

event client started()

keyframes slide_margin
  0% opacity=1
  100% translate=\"0 24\" opacity=0

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state open = true
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=\"slide_margin 200ms ease-in\"
      button press=close
        text \"Close\"
";

pub(crate) const KIND: Kind = Kind {
    id: "exit-animation.placement",
    rule: "A leaving box is out of layout, so keyframes that only place a box among its neighbors do nothing during `-primer-exit-animation=`.",
    fix: "Move the leaving box with `translate` instead of placement properties.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "margin-top=24", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Whether `property` only places a box among its neighbors, doing nothing on a
/// leaving box (D30). `width` and `height` are intentionally excluded: they
/// draw the leaving box at the keyed size (D29).
pub(crate) fn is_placement_only(property: &str) -> bool {
    matches!(
        property,
        "margin"
            | "margin-top"
            | "margin-right"
            | "margin-bottom"
            | "margin-left"
            | "top"
            | "right"
            | "bottom"
            | "left"
            | "inset"
            | "position"
            | "order"
            | "flex-grow"
            | "flex-shrink"
            | "flex-basis"
            | "align-self"
            | "justify-self"
            | "grid-column"
            | "grid-row"
            | "grid-area"
            | "grid-column-start"
            | "grid-column-end"
            | "grid-row-start"
            | "grid-row-end"
    )
}

/// Every placement-only key in a `keyframes` block named by any
/// `-primer-exit-animation=` in the program.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    if program.keyframes.is_empty() {
        return Vec::new();
    }
    let mut uses: Vec<(usize, Option<usize>, usize, Span)> = Vec::new();
    for component in meter.each(&program.components) {
        collect_exits(&component.view, component.file.0, meter, &mut uses);
    }
    if uses.is_empty() {
        return Vec::new();
    }
    let mut warned = Vec::new();
    let mut seen: Vec<(usize, Option<usize>)> = Vec::new();
    for (keyframes, heading, use_file, use_at) in meter.each(uses) {
        meter.charge(seen.len().saturating_add(1));
        if seen.contains(&(keyframes, heading)) { // unmetered: charged above
            continue;
        }
        seen.push((keyframes, heading));
        let Some(block) = program.keyframes.get(keyframes) else { continue };
        let frames: &[FrameDecl] = match heading {
            Some(at) => block.headings.get(at).map_or(&[], |h| h.frames.as_slice()),
            None => block.frames.as_slice(),
        };
        let block_name = block.name.text.as_str();
        let mut warned_props: Vec<&str> = Vec::new();
        for frame in meter.each(frames) {
            let mut spans: Vec<Span> = Vec::new();
            for key in meter.each(&frame.keys) {
                if !is_placement_only(key.property.as_str()) {
                    continue;
                }
                meter.charge(spans.len().saturating_add(1));
                if spans.contains(&key.span) { // unmetered: charged above
                    continue;
                }
                spans.push(key.span);
                let repeated_margin = key.property.starts_with("margin-")
                    && meter.each(&frame.keys).filter(|other| other.span == key.span).count() > 1;
                let shown = if repeated_margin { "margin" } else { key.property.as_str() };
                meter.charge(warned_props.len().saturating_add(1));
                if warned_props.contains(&shown) { // unmetered: charged above
                    continue;
                }
                warned_props.push(shown);
                let message = format!("`{shown}` does nothing on a leaving box; move it with `translate`");
                meter.charge(message.len().saturating_add(block_name.len()));
                warned.push(Warned {
                    file: block.file.0,
                    at: key.span,
                    kind: KIND,
                    message,
                    fix: Cow::Borrowed(KIND.fix),
                    write: None,
                    also: vec![Seen {
                        file: use_file,
                        at: use_at,
                        note: format!("used as an exit animation for `{block_name}` here"),
                    }],
                });
            }
        }
    }
    warned
}

fn record_exit(animation: &Animation, file: usize, out: &mut Vec<(usize, Option<usize>, usize, Span)>) {
    out.push((animation.keyframes, animation.heading, file, animation.span));
}

fn collect_exits(nodes: &[ViewNode], file: usize, meter: &Meter, out: &mut Vec<(usize, Option<usize>, usize, Span)>) {
    for node in meter.each(nodes) {
        match node {
            ViewNode::Element(element) => {
                if let Some(exit) = &element.exit_animation {
                    record_exit(exit, file, out);
                }
                for joined in meter.each(&element.exit_joins) {
                    record_exit(joined, file, out);
                }
                collect_exits(&element.children, file, meter, out);
            }
            ViewNode::If { then, otherwise, .. } => {
                collect_exits(core::slice::from_ref(then.as_ref()), file, meter, out);
                if let Some(otherwise) = otherwise {
                    collect_exits(core::slice::from_ref(otherwise.as_ref()), file, meter, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    collect_exits(core::slice::from_ref(&case.shows), file, meter, out);
                }
            }
            ViewNode::Use(used) => collect_exits(&used.children, file, meter, out),
            ViewNode::For(row) => {
                let nodes = if row.inline { &row.body } else { &row.row.children };
                collect_exits(nodes, file, meter, out);
            }
            ViewNode::Children { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_placement_only;

    #[test]
    fn placement_only_matches_d30_list_and_excludes_size_and_transform() {
        for key in [
            "margin",
            "margin-top",
            "margin-right",
            "margin-bottom",
            "margin-left",
            "top",
            "right",
            "bottom",
            "left",
            "inset",
            "position",
            "order",
            "flex-grow",
            "flex-shrink",
            "flex-basis",
            "align-self",
            "justify-self",
            "grid-column",
            "grid-row",
            "grid-area",
            "grid-column-start",
            "grid-column-end",
            "grid-row-start",
            "grid-row-end",
        ] {
            assert!(is_placement_only(key), "`{key}` should be placement-only");
        }
        for key in ["width", "height", "translate", "opacity", "scale", "rotate", "background-color", "padding-top"] {
            assert!(!is_placement_only(key), "`{key}` must not be placement-only");
        }
    }
}
