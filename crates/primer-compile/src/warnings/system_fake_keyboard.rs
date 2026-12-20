//! `system.fake_keyboard`: warns when a view hand-draws a fake OS QWERTY soft
//! keyboard, iOS telephone keypad (`ABC`/`DEF`/… sublabels), or `"From Messages"`
//! OTP AutoFill bar instead of using `<input>` with `autofocus` / `autocomplete`.

use std::borrow::Cow;
use std::collections::BTreeSet;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Checked, ElementDecl, Expr, ExprKind, Part, ViewNode};
use crate::refusals::{File, Mark};
use crate::syntax::Span;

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

  action tap_key
    exit

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Home(tap_key=tap_key)

component Home
  props
    tap_key: action

  view
    column
      row
        button press=tap_key
          text \"Q\"
        button press=tap_key
          text \"W\"
        button press=tap_key
          text \"E\"
        button press=tap_key
          text \"R\"
        button press=tap_key
          text \"T\"
        button press=tap_key
          text \"Y\"
        button press=tap_key
          text \"U\"
        button press=tap_key
          text \"I\"
      row
        button press=tap_key
          text \"A\"
        button press=tap_key
          text \"S\"
        button press=tap_key
          text \"D\"
        button press=tap_key
          text \"F\"
        button press=tap_key
          text \"G\"
        button press=tap_key
          text \"H\"
        button press=tap_key
          text \"J\"
",
);

const QUIET: &str = concat!(
    "\
routes nav
  home \"/\"

event client started()

component App
  state name = \"\"

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action edit(value: string)
    name = value

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Home(name=name, edit=edit)

component Home
  props
    name: string
    edit: action(string)

  view
    column padding-bottom=\"env(bottom-inset)\"
      input id=\"name\" label=\"Your name\" value=name change=edit placeholder=\"Your name\" autofocus=true return-key=\"next\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "system.fake_keyboard",
    rule: "Do not hand-draw OS QWERTY keyboards, telephone keypads, or \"From Messages\" AutoFill bars in Primer views; use `<input>` with `type`, `autocomplete`, `return-key`, `autofocus`, and `env(bottom-inset)` so Play preview, Recordings, and devices render the native soft keyboard.",
    fix: "Delete the fake keyboard layout and use a real `<input>` element (with `autofocus=true`, `type=...`, `autocomplete=...`, `return-key=...`) and `padding-bottom=\"env(bottom-inset)\"`.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark {
            file: "main",
            text: "text \"Q\"",
            nth: 0,
        },
        assets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

const QWERTY_TOP_ROW: &[u8] = b"qwertyuiop";
const TELEPHONE_SUBLABELS: &[&str] = &["abc", "def", "ghi", "jkl", "mno", "pqrs", "tuv", "wxyz"];

struct CollectedText {
    span: Span,
    lower: String,
}

pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for component in meter.each(&program.components) {
        if program.files.get(component.file.0).is_some_and(|file| file.shipped) {
            continue;
        }
        let mut texts = Vec::new();
        for node in meter.each(&component.view) {
            collect_texts(node, meter, &mut texts);
        }
        if let Some((span, message)) = detect_fake_keyboard(&texts, meter) {
            warned.push(Warned {
                file: component.file.0,
                at: span,
                kind: KIND,
                message: message.to_string(),
                fix: Cow::Borrowed(KIND.fix),
                write: None,
                also: Vec::new(),
            });
        }
    }
    warned
}

fn detect_fake_keyboard(texts: &[CollectedText], meter: &Meter) -> Option<(Span, &'static str)> {
    let mut single_letters = BTreeSet::new();
    let mut first_qwerty_span: Option<Span> = None;
    let mut phone_sublabels = BTreeSet::new();
    let mut first_phone_span: Option<Span> = None;

    for item in meter.each(texts) {
        let trimmed = item.lower.trim();
        if trimmed == "from messages" || trimmed.starts_with("from messages ") || trimmed.contains("from messages\n") {
            return Some((item.span, "this view looks like a hand-drawn OS \"From Messages\" OTP AutoFill bar"));
        }
        if trimmed.len() == 1 {
            let b = trimmed.as_bytes()[0];
            if b.is_ascii_alphabetic() {
                single_letters.insert(b);
                if first_qwerty_span.is_none() && QWERTY_TOP_ROW.contains(&b) {
                    first_qwerty_span = Some(item.span);
                }
            }
        } else {
            for &sub in TELEPHONE_SUBLABELS {
                // unmetered: fixed compile-time 8-entry phone keypad sublabel table
                if trimmed == sub {
                    phone_sublabels.insert(sub);
                    if first_phone_span.is_none() {
                        first_phone_span = Some(item.span);
                    }
                }
            }
        }
    }

    let qwerty_top_hits = QWERTY_TOP_ROW
        .iter()
        .filter(|b| single_letters.contains(b))
        .count();
    if single_letters.len() >= 15 && qwerty_top_hits >= 6 {
        if let Some(span) = first_qwerty_span {
            return Some((span, "this view looks like a hand-drawn QWERTY soft keyboard"));
        }
    }

    if phone_sublabels.len() >= 4 {
        if let Some(span) = first_phone_span {
            return Some((span, "this view looks like a hand-drawn OS telephone keypad"));
        }
    }

    None
}

fn collect_texts(node: &ViewNode, meter: &Meter, out: &mut Vec<CollectedText>) {
    match node {
        ViewNode::Element(element) => {
            collect_element_text(element, meter, out);
            for child in meter.each(&element.children) {
                collect_texts(child, meter, out);
            }
        }
        ViewNode::Use(used) => {
            for child in meter.each(&used.children) {
                collect_texts(child, meter, out);
            }
        }
        ViewNode::If { then, otherwise, .. } => {
            collect_texts(then, meter, out);
            if let Some(other) = otherwise {
                collect_texts(other, meter, out);
            }
        }
        ViewNode::Match { cases, .. } => {
            for case in meter.each(cases) {
                collect_texts(&case.shows, meter, out);
            }
        }
        ViewNode::For(rows) => {
            for child in meter.each(&rows.body) {
                collect_texts(child, meter, out);
            }
            for child in meter.each(&rows.row.children) {
                collect_texts(child, meter, out);
            }
        }
        ViewNode::Children { .. } => {}
    }
}

fn collect_element_text(element: &ElementDecl, meter: &Meter, out: &mut Vec<CollectedText>) {
    let Some(content) = &element.content else { return };
    let mut parts = Vec::new();
    collect_expr_literals(content.expr(), meter, &mut parts);
    for text in meter.each(&parts) {
        let lower = text.to_lowercase();
        if !lower.trim().is_empty() {
            out.push(CollectedText { span: element.span, lower });
        }
    }
}

fn collect_expr_literals(expr: &Expr, meter: &Meter, out: &mut Vec<String>) {
    match &expr.kind {
        ExprKind::Text(text) => out.push(text.clone()),
        ExprKind::Template(parts) => {
            let mut joined = String::new();
            for part in meter.each(parts) {
                match part {
                    Part::Text(s) => joined.push_str(s),
                    Part::Value(_) => {
                        if !joined.ends_with(' ') {
                            joined.push(' ');
                        }
                    }
                }
            }
            if !joined.trim().is_empty() {
                out.push(joined);
            }
        }
        ExprKind::As(inner) | ExprKind::Unwrap(inner) => collect_expr_literals(inner, meter, out),
        ExprKind::If { then, otherwise, .. } => {
            collect_expr_literals(then, meter, out);
            collect_expr_literals(otherwise, meter, out);
        }
        ExprKind::Match { cases, .. } => {
            for case in meter.each(cases) {
                collect_expr_literals(&case.value, meter, out);
            }
        }
        _ => {}
    }
}
