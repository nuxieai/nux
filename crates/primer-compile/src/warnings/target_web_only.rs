//! `target.web_only`: a Web-DOM-only construct (`popover`, `popovertarget`,
//! `commandfor`/`command`, `font-variant-numeric`, `box-shadow` with `inset`,
//! or desktop keyboard/pointer event handlers `key`/`keyup`/`dblclick`/`contextmenu`)
//! used in a program whose `nux.toml` `[experience].targets` explicitly lists
//! only native platforms (no `web:*` target).

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{AttributeDecl, AttributeFrom, Checked, ElementDecl, KeyValue, Keyed, Shown, ViewNode};
use crate::refusals::{File, Mark};
use crate::syntax::Span;
use crate::words;

const WARNED: &str = "\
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
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      column id=\"tip\" popover=\"auto\"
        text \"Details\"
      button press=close
        text \"Close\"
";

const QUIET: &str = "\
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
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      column id=\"tip\"
        text \"Details\"
      button press=close
        text \"Close\"
";

pub(crate) const KIND: Kind = Kind {
    id: "target.web_only",
    rule: "Web-DOM-only features (`popover`, `popovertarget`, `commandfor`, `font-variant-numeric`, `inset` shadows, and `key`/`keyup`/`dblclick`/`contextmenu` events) do nothing on native-only targets.",
    fix: "Add `\"web:web\"` to `[experience].targets` in `nux.toml`, or replace the web-only feature with a cross-platform Primer equivalent.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "popover=\"auto\"", nth: 0 },
        assets: &[],
        targets: &["ios:apple_app_store"],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Returns `true` when `targets` is explicitly declared non-empty and contains
/// no `web:*` deployment target.
fn is_native_only_targets(targets: &[String]) -> bool {
    !targets.is_empty() && !targets.iter().any(|t| t.starts_with("web:")) // unmetered: at most 8 supported target pairs
}

/// Returns `true` when `shown` (including any `Chosen` arm) contains a
/// non-`"normal"` `font-variant-numeric` keyword.
fn shown_uses_web_numeric_variant(shown: &Shown, meter: &Meter) -> bool {
    let mut stack = vec![shown];
    while let Some(node) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match node {
            Shown::Keyword(word) if word != "normal" => return true,
            Shown::Chosen { then, otherwise, .. } => {
                stack.push(then);
                stack.push(otherwise);
            }
            _ => {}
        }
    }
    false
}

/// Returns `true` when `shown` (including any `Chosen` arm) uses `Shown::InsetShadow`.
fn shown_uses_inset_shadow(shown: &Shown, meter: &Meter) -> bool {
    let mut stack = vec![shown];
    while let Some(node) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match node {
            Shown::InsetShadow(_) => return true,
            Shown::Chosen { then, otherwise, .. } => {
                stack.push(then);
                stack.push(otherwise);
            }
            _ => {}
        }
    }
    false
}

/// Resolves the `(file_index, span)` where an [`AttributeDecl`] was written,
/// skipping library-owned styles.
fn attribute_site(program: &Checked, component_file: usize, element: &ElementDecl, attr: &AttributeDecl) -> Option<(usize, Span)> {
    let (file, span) = match attr.from {
        AttributeFrom::Element => (component_file, attr.span),
        AttributeFrom::Style => match attr.lines.value.or(attr.lines.base).or(attr.lines.disabled) {
            Some(line) => (line.file, line.span),
            None => (component_file, element.class.unwrap_or(element.span)),
        },
    };
    if program.files.get(file).is_some_and(crate::checked::SourceFile::is_library) {
        return None;
    }
    Some((file, span))
}

fn push_warning(out: &mut Vec<Warned>, meter: &Meter, file: usize, at: Span, message: String) {
    if !meter.charge(message.len()) {
        return;
    }
    out.push(Warned {
        file,
        at,
        kind: KIND,
        message,
        fix: Cow::Borrowed(KIND.fix),
        write: None,
        also: Vec::new(),
    });
}

fn inspect_element(program: &Checked, component_file: usize, element: &ElementDecl, meter: &Meter, out: &mut Vec<Warned>) {
    if let Some(app) = element.app.as_deref() {
        if let Some(span) = app.popover_span {
            push_warning(
                out,
                meter,
                component_file,
                span,
                format!("`{}` only runs on Web DOM and has no effect on native-only targets", words::app::POPOVER),
            );
        }
        if let Some(span) = app.popover_target_span {
            push_warning(
                out,
                meter,
                component_file,
                span,
                format!("`{}` only runs on Web DOM and has no effect on native-only targets", words::app::POPOVER_TARGET),
            );
        }
        if let Some(span) = app.command_for_span {
            push_warning(
                out,
                meter,
                component_file,
                span,
                format!("`{}` only runs on Web DOM and has no effect on native-only targets", words::app::COMMAND_FOR),
            );
        } else if let Some(span) = app.command_span {
            push_warning(
                out,
                meter,
                component_file,
                span,
                format!("`{}` only runs on Web DOM and has no effect on native-only targets", words::app::COMMAND),
            );
        }
        for ev in meter.each(&app.events) {
            if matches!(
                ev.event,
                words::app::PLAN_EVENT_CONTEXTMENU
                    | words::app::PLAN_EVENT_DBLCLICK
                    | words::app::PLAN_EVENT_KEYDOWN
                    | words::app::PLAN_EVENT_KEYUP
            ) {
                push_warning(
                    out,
                    meter,
                    component_file,
                    ev.span,
                    format!("`{}=` only runs on Web DOM and has no effect on native-only targets", ev.attr_name),
                );
            }
        }
    }

    for attr in meter.each(&element.attributes) {
        if attr.name.text == words::FONT_VARIANT_NUMERIC {
            let uses_tabular = shown_uses_web_numeric_variant(&attr.value, meter)
                || attr.disabled.as_ref().is_some_and(|disabled| shown_uses_web_numeric_variant(disabled, meter));
            if uses_tabular && let Some((file, span)) = attribute_site(program, component_file, element, attr) {
                push_warning(
                    out,
                    meter,
                    file,
                    span,
                    format!("`{}` only runs on Web DOM and has no effect on native-only targets", words::FONT_VARIANT_NUMERIC),
                );
            }
        } else if attr.name.text == words::BOX_SHADOW {
            let uses_inset = shown_uses_inset_shadow(&attr.value, meter)
                || attr.disabled.as_ref().is_some_and(|disabled| shown_uses_inset_shadow(disabled, meter));
            if uses_inset && let Some((file, span)) = attribute_site(program, component_file, element, attr) {
                push_warning(
                    out,
                    meter,
                    file,
                    span,
                    format!("`{}` with `inset` only paints on Web DOM and is ignored on native-only targets", words::BOX_SHADOW),
                );
            }
        }
    }
}

/// Finds every Web-DOM-only construct in a program whose declared deployment
/// targets exclude `web:*`.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    if !is_native_only_targets(&program.targets) {
        return Vec::new();
    }
    let mut out = Vec::new();

    for component in meter.each(&program.components) {
        let component_file = component.file.0;
        if program.files.get(component_file).is_some_and(crate::checked::SourceFile::is_library) {
            continue;
        }
        let mut stack: Vec<&ViewNode> = component.view.iter().rev().collect(); // unmetered: root view children, popped under meter below
        while let Some(node) = stack.pop() {
            if !meter.charge(1) {
                return out;
            }
            match node {
                ViewNode::Element(element) => {
                    inspect_element(program, component_file, element, meter, &mut out);
                    for child in element.children.iter().rev() { // unmetered: pushed to bounded stack, each charged on pop
                        stack.push(child);
                    }
                }
                ViewNode::Use(used) => {
                    for child in used.children.iter().rev() { // unmetered: pushed to bounded stack, each charged on pop
                        stack.push(child);
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    if let Some(other) = otherwise {
                        stack.push(other);
                    }
                    stack.push(then);
                }
                ViewNode::For(rows) => {
                    for child in rows.row.children.iter().rev() { // unmetered: pushed to bounded stack, each charged on pop
                        stack.push(child);
                    }
                    for child in rows.body.iter().rev() { // unmetered: pushed to bounded stack, each charged on pop
                        stack.push(child);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in cases.iter().rev() { // unmetered: pushed to bounded stack, each charged on pop
                        stack.push(&case.shows);
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }

    for block in meter.each(&program.keyframes) {
        let file = block.file.0;
        if program.files.get(file).is_some_and(crate::checked::SourceFile::is_library) {
            continue;
        }
        for frame in meter.each(&block.frames) {
            for key in meter.each(&frame.keys) {
                if key.property == words::BOX_SHADOW
                    && let KeyValue::Look(Keyed::Written(shown)) = &key.value
                    && shown_uses_inset_shadow(shown, meter)
                {
                    push_warning(
                        &mut out,
                        meter,
                        file,
                        key.span,
                        format!("`{}` with `inset` only paints on Web DOM and is ignored on native-only targets", words::BOX_SHADOW),
                    );
                }
            }
        }
        for heading in meter.each(&block.headings) {
            for frame in meter.each(&heading.frames) {
                for key in meter.each(&frame.keys) {
                    if key.property == words::BOX_SHADOW
                        && let KeyValue::Look(Keyed::Written(shown)) = &key.value
                        && shown_uses_inset_shadow(shown, meter)
                    {
                        push_warning(
                            &mut out,
                            meter,
                            file,
                            key.span,
                            format!("`{}` with `inset` only paints on Web DOM and is ignored on native-only targets", words::BOX_SHADOW),
                        );
                    }
                }
            }
        }
    }

    out
}
