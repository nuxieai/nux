//! `system.fake_permission_alert`: warns when a view hand-draws an iOS or
//! Android OS permission dialog instead of invoking the real `nux/app` extern.

use std::borrow::Cow;

use primer_plan::Tables;

use super::system_ui_shared::{Summary, TextKind, TextPiece, TextSite, contains_whole_word, run_detector};
use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
use crate::refusals::{File, Mark};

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
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

const IOS_WOULD_LIKE_PHRASES: &[&str] = &[
    "would like to send you notifications",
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
];

const ANDROID_ALLOW_SUFFIXES: &[&str] = &[
    "to send you notifications?",
    "to take pictures and record video?",
    "to record audio?",
    "to access this device's location?",
    "to access photos and videos on this device?",
];

const PERMISSION_CONTEXT_WORDS: &[&str] = &[
    "notification",
    "notifications",
    "tracking",
    "camera",
    "microphone",
    "photo",
    "photos",
    "location",
    "contact",
    "contacts",
    "calendar",
    "calendars",
    "reminder",
    "reminders",
    "bluetooth",
    "motion",
    "speech",
];

#[derive(Clone, Default, PartialEq, Eq)]
struct PermissionSummary {
    would_like_site: Option<TextSite>,
    dont_allow_site: Option<TextSite>,
    has_allow_button: bool,
    context_site: Option<TextSite>,
}

impl Summary for PermissionSummary {
    type Hit = TextSite;

    fn feed(&mut self, piece: &TextPiece, _meter: &Meter) -> Option<Self::Hit> {
        if piece.kind != TextKind::Content {
            return None;
        }
        let trimmed = piece.lower.trim();
        if !piece.approx && trimmed == "ask app not to track" {
            return Some(piece.site);
        }
        // Android system dialog titles always start with "Allow <AppName> to ...?"
        if trimmed.starts_with("allow ") {
            for suffix in ANDROID_ALLOW_SUFFIXES {
                // unmetered: fixed compile-time phrase table
                if trimmed.contains(suffix) {
                    return Some(piece.site);
                }
            }
        }
        // iOS system dialog titles contain `"<App>" Would Like to ...` (either quoted
        // app name standalone, or corroborated by Allow / Don't Allow controls).
        for phrase in IOS_WOULD_LIKE_PHRASES {
            // unmetered: fixed compile-time phrase table
            if let Some(pos) = trimmed.find(phrase) {
                let prefix = trimmed.get(..pos).unwrap_or("").trim();
                let is_quoted_ios_title = prefix.starts_with('"') && prefix.ends_with('"') && prefix.len() >= 2;
                if is_quoted_ios_title {
                    return Some(piece.site);
                }
                if self.would_like_site.is_none() {
                    self.would_like_site = Some(piece.site);
                }
                break;
            }
        }
        if !piece.approx && (trimmed == "don't allow" || trimmed == "dont allow") {
            if self.dont_allow_site.is_none() {
                self.dont_allow_site = Some(piece.site);
            }
        } else if !piece.approx
            && (trimmed == "allow"
                || trimmed == "allow while using app"
                || trimmed == "while using the app")
        {
            self.has_allow_button = true;
        }
        if self.context_site.is_none() {
            for kw in PERMISSION_CONTEXT_WORDS {
                // unmetered: fixed compile-time word table
                if contains_whole_word(trimmed, kw) {
                    self.context_site = Some(piece.site);
                    break;
                }
            }
        }
        None
    }

    fn combine(&self, other: &Self, _meter: &Meter) -> Self {
        Self {
            would_like_site: self.would_like_site.or(other.would_like_site),
            dont_allow_site: self.dont_allow_site.or(other.dont_allow_site),
            has_allow_button: self.has_allow_button || other.has_allow_button,
            context_site: self.context_site.or(other.context_site),
        }
    }

    fn finish(&self) -> Option<Self::Hit> {
        if let Some(site) = self.would_like_site
            && (self.dont_allow_site.is_some() || self.has_allow_button)
        {
            return Some(site);
        }
        if let (Some(dont_site), true, Some(ctx_site)) =
            (self.dont_allow_site, self.has_allow_button, self.context_site)
        {
            return Some(if ctx_site.file == dont_site.file && ctx_site.span.start <= dont_site.span.start {
                ctx_site
            } else {
                dont_site
            });
        }
        None
    }

    fn evidence_score(&self) -> u32 {
        u32::from(self.would_like_site.is_some())
            .saturating_add(u32::from(self.dont_allow_site.is_some()))
            .saturating_add(u32::from(self.has_allow_button))
            .saturating_add(u32::from(self.context_site.is_some()))
    }
}

pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    run_detector::<PermissionSummary>(program, meter)
        .into_iter()
        .map(|site| Warned {
            file: site.file,
            at: site.span,
            kind: KIND,
            message: "this view looks like a hand-drawn OS permission alert".to_string(),
            fix: Cow::Borrowed(KIND.fix),
            write: None,
            also: Vec::new(),
        })
        .collect()
}
