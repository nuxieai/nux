//! `system.fake_os_sheet`: warns when a view hand-draws a fake OS HealthKit,
//! Health Connect, StoreKit/Google Play purchase, OAuth, or App Store Review sheet.

use std::borrow::Cow;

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

  action leave
    exit

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Home(close=leave)

component Home
  props
    close: action

  view
    column
      text \"Health Access\"
      button press=close
        text \"Turn On All\"
",
);

const QUIET: &str = concat!(
    "\
use HealthAccessResult, requestHealthAccess from \"nux/health\"

routes nav
  home \"/\"

event client started()

component App
  mutation health: HealthAccessResult

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action connect
    send health = requestHealthAccess(read=[\"steps\", \"sleep\"], write=[])

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Home(connect=connect)

component Home
  props
    connect: action

  view
    column
      text \"Sync your daily steps and sleep.\"
      button press=connect
        text \"Connect Apple Health\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "system.fake_os_sheet",
    rule: "Do not hand-draw OS system sheets (HealthKit/Health Connect, StoreKit/Google Play purchase confirmation, ASWebAuthenticationSession OAuth alerts, or App Store rating alerts) in Primer views; call the real `nux/health`, `nux/store`, or `nux/auth` externs instead.",
    fix: "Remove the fake OS sheet and invoke `requestHealthAccess(...)` (`nux/health`), `purchase(...)` / `requestReview()` (`nux/store`), or `authenticateWeb(...)` (`nux/auth`) so Play, Recordings, and native SDKs render the real platform sheet.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark {
            file: "main",
            text: "text \"Health Access\"",
            nth: 0,
        },
        assets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

const DIRECT_SHEET_PHRASES: &[(&str, &str)] = &[
    ("double click to pay", "this view looks like a hand-drawn StoreKit/Apple Pay purchase sheet"),
    ("double-click to pay", "this view looks like a hand-drawn StoreKit/Apple Pay purchase sheet"),
    ("double click to subscribe", "this view looks like a hand-drawn StoreKit purchase sheet"),
    ("double-click to subscribe", "this view looks like a hand-drawn StoreKit purchase sheet"),
    ("confirm with side button", "this view looks like a hand-drawn StoreKit purchase sheet"),
    ("tap a star to rate it on the app store", "this view looks like a hand-drawn App Store review prompt"),
];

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
        if let Some((span, message)) = detect_fake_os_sheet(&texts, meter) {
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

fn detect_fake_os_sheet(texts: &[CollectedText], meter: &Meter) -> Option<(Span, &'static str)> {
    let mut health_header_span: Option<Span> = None;
    let mut has_turn_on_all = false;
    let mut has_health_context = false;

    for item in meter.each(texts) {
        let trimmed = item.lower.trim();
        for &(phrase, msg) in DIRECT_SHEET_PHRASES {
            // unmetered: fixed compile-time phrase table
            if trimmed.contains(phrase) {
                return Some((item.span, msg));
            }
        }
        if trimmed.contains("wants to use") && trimmed.contains("to sign in") {
            return Some((item.span, "this view looks like a hand-drawn OAuth system alert"));
        }
        if trimmed == "health access" || trimmed == "apple health access" || trimmed == "allow all" {
            if trimmed.contains("health") && health_header_span.is_none() {
                health_header_span = Some(item.span);
            }
        }
        if trimmed == "turn on all" || trimmed == "allow all" {
            has_turn_on_all = true;
            if health_header_span.is_none() {
                health_header_span = Some(item.span);
            }
        }
        if trimmed.contains("health access")
            || trimmed.contains("healthkit")
            || trimmed.contains("health connect")
            || trimmed.contains("apple health")
            || trimmed == "health"
        {
            has_health_context = true;
            if trimmed == "health access" {
                health_header_span = Some(item.span);
            }
        }
    }

    if has_turn_on_all && has_health_context {
        if let Some(span) = health_header_span {
            return Some((span, "this view looks like a hand-drawn HealthKit/Health Connect permissions sheet"));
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
        let lower = text
            .to_lowercase()
            .replace(['\u{2018}', '\u{2019}'], "'")
            .replace(['\u{201C}', '\u{201D}'], "\"");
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
