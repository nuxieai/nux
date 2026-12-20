//! `system.fake_os_sheet`: warns when a view hand-draws a fake OS HealthKit,
//! Health Connect, StoreKit/Google Play purchase, OAuth, or App Store Review sheet.

use std::borrow::Cow;

use primer_plan::Tables;

use super::system_ui_shared::{CollectedText, collect_visible_branches};
use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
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

const STANDALONE_PURCHASE_LABELS: &[&str] = &[
    "double click to pay",
    "double-click to pay",
    "double click to subscribe",
    "double-click to subscribe",
    "confirm with side button",
];

pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for component in meter.each(&program.components) {
        if program.files.get(component.file.0).is_some_and(|file| file.shipped) {
            continue;
        }
        let branches = collect_visible_branches(program, component, meter);
        for branch in meter.each(&branches) {
            if let Some((span, message)) = detect_fake_os_sheet(branch, meter) {
                warned.push(Warned {
                    file: component.file.0,
                    at: span,
                    kind: KIND,
                    message: message.to_string(),
                    fix: Cow::Borrowed(KIND.fix),
                    write: None,
                    also: Vec::new(),
                });
                break;
            }
        }
    }
    warned
}

fn detect_fake_os_sheet(texts: &[CollectedText], meter: &Meter) -> Option<(Span, &'static str)> {
    let mut health_header_span: Option<Span> = None;
    let mut has_turn_on_all = false;
    let mut has_health_context = false;
    let mut google_play_span: Option<Span> = None;
    let mut has_play_buy_cta = false;

    for item in meter.each(texts) {
        let trimmed = item.lower.trim();
        for &phrase in STANDALONE_PURCHASE_LABELS {
            // unmetered: fixed compile-time phrase table
            if trimmed == phrase
                || (trimmed.starts_with(phrase) && trimmed.len() <= phrase.len().saturating_add(12))
            {
                return Some((item.span, "this view looks like a hand-drawn StoreKit/Apple Pay purchase sheet"));
            }
        }
        if trimmed.contains("tap a star to rate it on the app store") {
            return Some((item.span, "this view looks like a hand-drawn App Store review prompt"));
        }
        if trimmed.contains("wants to use") && trimmed.contains("to sign in") {
            return Some((item.span, "this view looks like a hand-drawn OAuth system alert"));
        }
        if (trimmed == "google play" || trimmed.starts_with("google play "))
            && google_play_span.is_none()
        {
            google_play_span = Some(item.span);
        }
        if trimmed == "1-tap buy" || trimmed == "one-tap buy" || trimmed == "1-tap subscribe" {
            has_play_buy_cta = true;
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
            if trimmed == "health access" || trimmed == "apple health access" {
                health_header_span = Some(item.span);
            }
        }
    }

    if has_turn_on_all && has_health_context && let Some(span) = health_header_span {
        return Some((span, "this view looks like a hand-drawn HealthKit/Health Connect permissions sheet"));
    }
    if let (Some(play_span), true) = (google_play_span, has_play_buy_cta) {
        return Some((play_span, "this view looks like a hand-drawn Google Play purchase sheet"));
    }
    None
}
