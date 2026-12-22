//! `target.web_only`: a Web-DOM-only construct (`popover`, `popovertarget`,
//! `commandfor`/`command`, `font-variant-numeric`, `box-shadow` with `inset`,
//! or desktop keyboard/pointer event handlers `key`/`keyup`/`dblclick`/`contextmenu`)
//! used in a program whose `nux.toml` `[experience].targets` explicitly lists
//! only native platforms (no `web:*` target).

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{AttributeDecl, AttributeFrom, Checked, ElementDecl, ExprKind, KeyValue, Keyed, Shown, ViewNode};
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

/// Returns `true` when `shown` (following only reachable `Chosen` arms for
/// literal Boolean conditions) contains a non-`"normal"` `font-variant-numeric`
/// keyword.
fn shown_uses_web_numeric_variant(shown: &Shown, meter: &Meter) -> bool {
    let mut stack = vec![shown];
    while let Some(node) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match node {
            Shown::Keyword(word) if word != "normal" => return true,
            Shown::Chosen { condition, then, otherwise } => match condition.kind {
                ExprKind::Boolean(true) => stack.push(then),
                ExprKind::Boolean(false) => stack.push(otherwise),
                _ => {
                    stack.push(then);
                    stack.push(otherwise);
                }
            },
            _ => {}
        }
    }
    false
}

/// Returns `true` when `shown` (following only reachable `Chosen` arms for
/// literal Boolean conditions) uses `Shown::InsetShadow`.
fn shown_uses_inset_shadow(shown: &Shown, meter: &Meter) -> bool {
    let mut stack = vec![shown];
    while let Some(node) = stack.pop() {
        if !meter.charge(1) {
            return false;
        }
        match node {
            Shown::InsetShadow(_) => return true,
            Shown::Chosen { condition, then, otherwise } => match condition.kind {
                ExprKind::Boolean(true) => stack.push(then),
                ExprKind::Boolean(false) => stack.push(otherwise),
                _ => {
                    stack.push(then);
                    stack.push(otherwise);
                }
            },
            _ => {}
        }
    }
    false
}

/// Site of an offending style attribute: either its own source line/attribute,
/// or a fallback to the element's `class=` choice when multiple styles merge
/// dynamically.
enum AttributeSite {
    Exact(usize, Span),
    ClassFallback(usize, Span),
}

/// Resolves the source site where a specific reachable value of `attr` was
/// written, checking style `:disabled` / `:checked` override lines BEFORE
/// falling back to `AttributeFrom::Element` (since `Checker::placed` preserves
/// `AttributeFrom::Element` when a style state part overrides an inline
/// attribute), and skipping library-owned styles.
fn attribute_site(
    program: &Checked,
    component_file: usize,
    element: &ElementDecl,
    attr: &AttributeDecl,
    shown: &Shown,
    is_disabled_part: bool,
    matcher: fn(&Shown, &Meter) -> bool,
    meter: &Meter,
) -> Option<AttributeSite> {
    let fallback = || AttributeSite::ClassFallback(component_file, element.class.unwrap_or(element.span));
    let (site, file) = if is_disabled_part {
        match attr.lines.disabled {
            Some(line) => (AttributeSite::Exact(line.file, line.span), line.file),
            None => (fallback(), component_file),
        }
    } else if let Some(line) = attr.lines.value {
        (AttributeSite::Exact(line.file, line.span), line.file)
    } else if attr.lines.checked {
        match shown {
            Shown::Chosen { condition, then, otherwise } => {
                let then_hit = !matches!(condition.kind, ExprKind::Boolean(false)) && matcher(then, meter);
                let base_hit = !matches!(condition.kind, ExprKind::Boolean(true)) && matcher(otherwise, meter);
                match (then_hit, base_hit) {
                    (true, false) => match attr.lines.checked_line {
                        Some(line) => (AttributeSite::Exact(line.file, line.span), line.file),
                        None => (fallback(), component_file),
                    },
                    (false, true) => {
                        if attr.from == AttributeFrom::Element {
                            (AttributeSite::Exact(component_file, attr.span), component_file)
                        } else if let Some(line) = attr.lines.base {
                            (AttributeSite::Exact(line.file, line.span), line.file)
                        } else {
                            (fallback(), component_file)
                        }
                    }
                    _ => (fallback(), component_file),
                }
            }
            _ => match attr.lines.checked_line {
                Some(line) => (AttributeSite::Exact(line.file, line.span), line.file),
                None => (fallback(), component_file),
            },
        }
    } else if attr.from == AttributeFrom::Element {
        (AttributeSite::Exact(component_file, attr.span), component_file)
    } else {
        (fallback(), component_file)
    };
    if program.files.get(file).is_some_and(crate::checked::SourceFile::is_library) {
        return None;
    }
    Some(site)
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

    // Collect properties that fall back to the element's `class=` span so
    // `warnings::listed` deduplication by `(file, span, id)` never silently
    // drops a second distinct web-only feature on the same conditional `class=`.
    let mut class_fallback: Option<(usize, Span, Vec<&'static str>)> = None;
    let mut record_attr = |site: AttributeSite, label: &'static str, single_message: String, out: &mut Vec<Warned>| {
        match site {
            AttributeSite::Exact(file, span) => push_warning(out, meter, file, span, single_message),
            AttributeSite::ClassFallback(file, span) => {
                let entry = class_fallback.get_or_insert_with(|| (file, span, Vec::new()));
                if !entry.2.contains(&label) {
                    entry.2.push(label);
                }
            }
        }
    };

    for attr in meter.each(&element.attributes) {
        let is_numeric = attr.name.text == words::FONT_VARIANT_NUMERIC;
        let is_shadow = attr.name.text == words::BOX_SHADOW;
        if !is_numeric && !is_shadow {
            continue;
        }
        let (primary, conditional_disabled) = attr.held(element.disabled.as_ref());
        let primary_is_disabled = attr
            .disabled
            .as_ref()
            .is_some_and(|disabled| std::ptr::eq(disabled, primary));
        let reachable = [
            Some((primary, primary_is_disabled)),
            conditional_disabled.map(|(_, disabled)| (disabled, true)),
        ];
        for (shown, is_disabled_part) in reachable.into_iter().flatten() {
            // unmetered: fixed two-element array (primary + optional conditional :disabled)
            if is_numeric && shown_uses_web_numeric_variant(shown, meter) {
                if let Some(site) = attribute_site(
                    program,
                    component_file,
                    element,
                    attr,
                    shown,
                    is_disabled_part,
                    shown_uses_web_numeric_variant,
                    meter,
                ) {
                    record_attr(
                        site,
                        "`font-variant-numeric`",
                        format!("`{}` only runs on Web DOM and has no effect on native-only targets", words::FONT_VARIANT_NUMERIC),
                        out,
                    );
                }
            } else if is_shadow
                && shown_uses_inset_shadow(shown, meter)
                && let Some(site) = attribute_site(
                    program,
                    component_file,
                    element,
                    attr,
                    shown,
                    is_disabled_part,
                    shown_uses_inset_shadow,
                    meter,
                )
            {
                record_attr(
                    site,
                    "`box-shadow` with `inset`",
                    format!("`{}` with `inset` only paints on Web DOM and is ignored on native-only targets", words::BOX_SHADOW),
                    out,
                );
            }
        }
    }

    if let Some((file, span, mut labels)) = class_fallback {
        labels.sort_unstable();
        let message = match labels.as_slice() {
            [only] => {
                if *only == "`box-shadow` with `inset`" {
                    format!("`{}` with `inset` only paints on Web DOM and is ignored on native-only targets", words::BOX_SHADOW)
                } else {
                    format!("{only} only runs on Web DOM and has no effect on native-only targets")
                }
            }
            many => format!("{} only run on Web DOM and have no effect on native-only targets", many.join(" and ")),
        };
        push_warning(out, meter, file, span, message);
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
