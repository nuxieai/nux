//! `text.ellipsis_wraps`: `text-overflow="ellipsis"` on text that wraps
//! (D9, UNIV-8128 finding 2). `white-space` alone owns wrapping, so
//! `text-overflow="ellipsis"` without `white-space="nowrap"` wraps and shows
//! no "…". When `white-space` is chosen by state or by `class=`, this warns
//! only when no branch says `"nowrap"`.
//!
//! Anchor rule: where `text-overflow` is written on the element, the warning
//! anchors on that attribute and offers an edit that inserts
//! `white-space="nowrap"` beside it when `white-space` is not already
//! written on the element or chosen by an expression. Where `text-overflow`
//! comes from a `style`, one warning goes on each wrapping text at its
//! `class=` use (with `also` pointing to the style's `text-overflow` line
//! when one line gives it) and no edit is offered.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{AttributeDecl, AttributeFrom, Checked, ComponentDecl, ElementDecl, Expr, ExprKind, Read, Shown, Ty, ViewNode};
use crate::refusals::{Edit, File, Mark, Seen};
use crate::syntax::Span;
use crate::words;

const ELLIPSIS: &str = "ellipsis";
const NOWRAP: &str = "nowrap";

/// The program the row's example gets the warning in: a `text` with
/// `text-overflow="ellipsis"` and no `white-space`.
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
      text \"Ten quiet minutes, every day.\" width=120 text-overflow=\"ellipsis\"
      button press=close
        text \"Close\"
",
);

/// The same program with `white-space="nowrap"` beside `text-overflow="ellipsis"`.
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
      text \"Ten quiet minutes, every day.\" width=120 white-space=\"nowrap\" text-overflow=\"ellipsis\"
      button press=close
        text \"Close\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "text.ellipsis_wraps",
    rule: "`text-overflow=\"ellipsis\"` only adds \"…\" to a single line that overflows sideways; text wraps by default unless `white-space=\"nowrap\"` keeps it on one line.",
    fix: "Add `white-space=\"nowrap\"` to keep the text on one line, or remove `text-overflow=\"ellipsis\"`.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "text-overflow=\"ellipsis\"", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Finds every text element whose resolved look asks for
/// `text-overflow="ellipsis"` while no branch of `white-space` says
/// `"nowrap"`.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for component in meter.each(&program.components) {
        for node in meter.each(&component.view) {
            nodes(program, component, node, meter, &mut warned);
        }
    }
    warned
}

fn nodes(program: &Checked, component: &ComponentDecl, node: &ViewNode, meter: &Meter, warned: &mut Vec<Warned>) {
    match node {
        ViewNode::Element(element) => {
            check_element(program, component, element, meter, warned);
            for child in meter.each(&element.children) {
                nodes(program, component, child, meter, warned);
            }
        }
        ViewNode::If { then, otherwise, .. } => {
            nodes(program, component, then, meter, warned);
            if let Some(otherwise) = otherwise {
                nodes(program, component, otherwise, meter, warned);
            }
        }
        ViewNode::Match { cases, .. } => {
            for case in meter.each(cases) {
                nodes(program, component, &case.shows, meter, warned);
            }
        }
        ViewNode::Use(used) => {
            for child in meter.each(&used.children) {
                nodes(program, component, child, meter, warned);
            }
        }
        ViewNode::For(row) => {
            let children = if row.inline { &row.body } else { &row.row.children };
            for child in meter.each(children) {
                nodes(program, component, child, meter, warned);
            }
        }
        ViewNode::Children { .. } => {}
    }
}

fn check_element(program: &Checked, component: &ComponentDecl, element: &ElementDecl, meter: &Meter, warned: &mut Vec<Warned>) {
    if element.run || element.input.is_some() {
        return;
    }
    let Some(overflow) = meter.each(&element.attributes).find(|attribute| attribute.name.text == words::TEXT_OVERFLOW) else {
        return;
    };
    if !attr_may_be_word(program, component, element, overflow, ELLIPSIS, false, meter) {
        return;
    }
    let white_space = meter.each(&element.attributes).find(|attribute| attribute.name.text == words::WHITE_SPACE);
    if white_space.is_some_and(|ws| attr_may_be_word(program, component, element, ws, NOWRAP, true, meter)) {
        return;
    }
    let (at, message, fix, write, also) = match overflow.from {
        AttributeFrom::Element => {
            let message = format!(
                "`{}=\"{ELLIPSIS}\"` shows no \"…\" on text that wraps; add `{}=\"{NOWRAP}\"` to keep it on one line",
                words::TEXT_OVERFLOW,
                words::WHITE_SPACE,
            );
            let write = safe_edit(element, overflow, white_space);
            (overflow.span, message, Cow::Borrowed(KIND.fix), write, Vec::new())
        }
        AttributeFrom::Style => {
            let at = element.class.unwrap_or(element.tag.span);
            let message = format!(
                "this style gives `{}=\"{ELLIPSIS}\"`, which shows no \"…\" on text that wraps; add `{}=\"{NOWRAP}\"` to keep it on one line",
                words::TEXT_OVERFLOW,
                words::WHITE_SPACE,
            );
            let fix = Cow::Owned(format!(
                "Add `{}=\"{NOWRAP}\"` to this `{}` or to its style, or remove `{}=\"{ELLIPSIS}\"`.",
                words::WHITE_SPACE,
                element.tag.text,
                words::TEXT_OVERFLOW,
            ));
            let also = match overflow.shown_line(element.disabled.as_ref()) {
                Some(line) => vec![Seen { file: line.file, at: line.span, note: format!("`{}=\"{ELLIPSIS}\"` comes from this style", words::TEXT_OVERFLOW) }],
                None => Vec::new(),
            };
            (at, message, fix, None, also)
        }
    };
    if !meter.charge(message.len().saturating_add(fix.len())) {
        return;
    }
    warned.push(Warned { file: component.file.0, at, kind: KIND, message, fix, write, also });
}

/// Inserts `white-space="nowrap"` right before `text-overflow="ellipsis"` when
/// `text-overflow="ellipsis"` is written unconditionally on the element and
/// `white-space` is absent or comes from a single non-parted style.
fn safe_edit(element: &ElementDecl, overflow: &AttributeDecl, white_space: Option<&AttributeDecl>) -> Option<Edit> {
    let literal_ellipsis = matches!(&overflow.value, Shown::Keyword(word) if word == ELLIPSIS) && !overflow.parted(element.disabled.as_ref());
    if !literal_ellipsis {
        return None;
    }
    let can_add_white_space = match white_space {
        None => true,
        Some(ws) => ws.from == AttributeFrom::Style && !ws.parted(element.disabled.as_ref()) && ws.lines.value.is_some(),
    };
    can_add_white_space.then(|| Edit {
        at: Span::new(overflow.span.start, overflow.span.start),
        text: format!("{}=\"{NOWRAP}\" ", words::WHITE_SPACE),
    })
}

fn attr_may_be_word(
    program: &Checked,
    component: &ComponentDecl,
    element: &ElementDecl,
    attribute: &AttributeDecl,
    word: &str,
    opaque: bool,
    meter: &Meter,
) -> bool {
    let (value, part) = attribute.held(element.disabled.as_ref());
    shown_may_be_word(program, component, value, word, opaque, meter)
        || part.is_some_and(|(_, part)| shown_may_be_word(program, component, part, word, opaque, meter))
}

fn shown_may_be_word(program: &Checked, component: &ComponentDecl, shown: &Shown, word: &str, opaque: bool, meter: &Meter) -> bool {
    if !meter.charge(1) {
        return opaque;
    }
    match shown {
        Shown::Keyword(written) => written == word,
        Shown::Chosen { then, otherwise, .. } => {
            shown_may_be_word(program, component, then, word, opaque, meter) || shown_may_be_word(program, component, otherwise, word, opaque, meter)
        }
        Shown::Fixed(expr) | Shown::Bound(expr) => {
            let mut derives = Vec::new();
            let mut facts = Vec::new();
            expr_may_be_word(program, component, expr, word, opaque, &mut derives, &mut facts, meter)
        }
        Shown::Unset
        | Shown::Percent(_)
        | Shown::Color(_)
        | Shown::Gradient(_)
        | Shown::Shadow(_)
        | Shown::InsetShadow(_)
        | Shown::Filter(_)
        | Shown::BackdropFilter(_)
        | Shown::Length(_)
        | Shown::Token(_)
        | Shown::Sides(_)
        | Shown::Apart(_)
        | Shown::Transition(_) => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn expr_may_be_word(
    program: &Checked,
    component: &ComponentDecl,
    expr: &Expr,
    word: &str,
    opaque: bool,
    derives: &mut Vec<usize>,
    facts: &mut Vec<usize>,
    meter: &Meter,
) -> bool {
    if !meter.charge(1) {
        return opaque;
    }
    match &expr.kind {
        ExprKind::Text(written) => written == word,
        ExprKind::If { then, otherwise, .. } => {
            expr_may_be_word(program, component, then, word, opaque, derives, facts, meter)
                || expr_may_be_word(program, component, otherwise, word, opaque, derives, facts, meter)
        }
        ExprKind::Match { cases, .. } => {
            for case in meter.each(cases) {
                if expr_may_be_word(program, component, &case.value, word, opaque, derives, facts, meter) {
                    return true;
                }
            }
            false
        }
        ExprKind::As(inner) => expr_may_be_word(program, component, inner, word, opaque, derives, facts, meter),
        ExprKind::Read(Read::Value { of, value }) => program.members(*of).get(*value).is_some_and(|member| member == word),
        ExprKind::Read(Read::Derive(index)) => {
            if !meter.charge(derives.len().saturating_add(1)) || derives.contains(index) {
                return opaque;
            }
            let Some(decl) = component.derives.get(*index) else { return opaque };
            derives.push(*index);
            let found = expr_may_be_word(program, component, &decl.value, word, opaque, derives, facts, meter);
            derives.pop();
            found
        }
        ExprKind::Read(Read::Fact(fact)) => {
            if !meter.charge(facts.len().saturating_add(1)) || facts.contains(&fact.0) {
                return opaque;
            }
            let Some(decl) = program.facts.get(fact.0) else { return opaque };
            facts.push(fact.0);
            let found = expr_may_be_word(program, component, &decl.value, word, opaque, derives, facts, meter);
            facts.pop();
            found
        }
        _ => match expr.ty {
            Ty::Enum(of) => {
                meter.charge(word.len());
                program.holds_value(of, word)
            }
            _ => opaque,
        },
    }
}
