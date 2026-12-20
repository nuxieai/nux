//! `system.fake_permission_alert`: warns when a view hand-draws an iOS or
//! Android OS permission dialog instead of invoking the real `nux/app` extern.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{
    Checked, ElementDecl, Expr, ExprKind, Part, ViewNode,
};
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
      text \"\\\"Demo\\\" Would Like to Send You Notifications\"
      row
        button press=close
          text \"Don't Allow\"
        button press=close
          text \"Allow\"
",
);

const QUIET: &str = concat!(
    "\
use PermissionStatus, requestNotificationPermission from \"nux/app\"

routes nav
  home \"/\"

event client started()

component App
  mutation asked: PermissionStatus

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  action ask
    send asked = requestNotificationPermission()

  view
",
    "    for e in stack(nav) key=e.id\n",
    "      Home(ask=ask)

component Home
  props
    ask: action

  view
    column
      text \"Stay on track with a daily reminder.\"
      button press=ask
        text \"Turn on notifications\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "system.fake_permission_alert",
    rule: "Do not hand-draw iOS or Android system permission alerts in Primer views; call the real `nux/app` permission externs so Play preview, Recordings, and native SDKs render the platform dialog automatically.",
    fix: "Remove the fake system alert and send `requestNotificationPermission()`, `requestTrackingPermission()`, `requestCameraPermission()`, or the matching `nux/app` extern instead.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark {
            file: "main",
            text: "text \"\\\"Demo\\\" Would Like to Send You Notifications\"",
            nth: 0,
        },
        assets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

const DIRECT_PERMISSION_PHRASES: &[&str] = &[
    "would like to send you notifications",
    "ask app not to track",
    "would like to access your camera",
    "would like to access the camera",
    "would like to access your microphone",
    "would like to access the microphone",
    "would like to access your photos",
    "would like to add to your photos",
    "would like to access your contacts",
    "would like to access your calendar",
    "would like to access your reminders",
    "would like to use your location",
    "to send you notifications?",
    "to take pictures and record video?",
    "to record audio?",
    "to access this device's location?",
    "to access photos and videos on this device?",
];

const PERMISSION_CONTEXT_KEYWORDS: &[&str] = &[
    "notification",
    "tracking",
    "camera",
    "microphone",
    "photo",
    "location",
    "contact",
    "calendar",
    "reminder",
    "bluetooth",
    "motion",
    "speech",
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
        if let Some(hit) = detect_fake_permission_alert(&texts, meter) {
            warned.push(Warned {
                file: component.file.0,
                at: hit,
                kind: KIND,
                message: "this view looks like a hand-drawn OS permission alert".to_string(),
                fix: Cow::Borrowed(KIND.fix),
                write: None,
                also: Vec::new(),
            });
        }
    }
    warned
}

fn detect_fake_permission_alert(texts: &[CollectedText], meter: &Meter) -> Option<Span> {
    let mut dont_allow_span: Option<Span> = None;
    let mut has_allow_button = false;
    let mut context_span: Option<Span> = None;

    for item in meter.each(texts) {
        let trimmed = item.lower.trim();
        for phrase in DIRECT_PERMISSION_PHRASES {
            // unmetered: fixed compile-time phrase table
            if trimmed.contains(phrase) {
                return Some(item.span);
            }
        }
        if trimmed == "don't allow" || trimmed == "dont allow" || trimmed == "don’t allow" {
            if dont_allow_span.is_none() {
                dont_allow_span = Some(item.span);
            }
        } else if trimmed == "allow" || trimmed == "allow while using app" || trimmed == "while using the app" {
            has_allow_button = true;
        }
        if context_span.is_none() {
            for kw in PERMISSION_CONTEXT_KEYWORDS {
                // unmetered: fixed compile-time keyword table
                if trimmed.contains(kw) {
                    context_span = Some(item.span);
                    break;
                }
            }
        }
    }

    if let (Some(dont_span), true, Some(ctx_span)) = (dont_allow_span, has_allow_button, context_span) {
        return Some(if ctx_span.start <= dont_span.start { ctx_span } else { dont_span });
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
        let lower = normalize_quotes(&text.to_lowercase());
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

fn normalize_quotes(input: &str) -> String {
    input.replace(['\u{2018}', '\u{2019}'], "'").replace(['\u{201C}', '\u{201D}'], "\"")
}
