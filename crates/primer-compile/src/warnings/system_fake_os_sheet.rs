//! `system.fake_os_sheet`: warns when a view hand-draws a fake OS HealthKit,
//! Health Connect, StoreKit/Google Play purchase, OAuth, or App Store Review sheet.

use std::borrow::Cow;

use primer_plan::Tables;

use super::system_ui_shared::{Summary, TextKind, TextPiece, TextSite, run_detector};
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
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

const EXACT_PURCHASE_LABELS: &[&str] = &[
    "double click to pay",
    "double-click to pay",
    "double click to subscribe",
    "double-click to subscribe",
    "confirm with side button",
];

#[derive(Clone, Default, PartialEq, Eq)]
struct SheetSummary {
    health_access_site: Option<TextSite>,
    health_brand_site: Option<TextSite>,
    turn_on_all_site: Option<TextSite>,
    has_sheet_action: bool,
    google_play_site: Option<TextSite>,
    has_play_buy_cta: bool,
}

impl Summary for SheetSummary {
    type Hit = (TextSite, &'static str);

    fn feed(&mut self, piece: &TextPiece, _meter: &Meter) -> Option<Self::Hit> {
        if piece.kind != TextKind::Content {
            return None;
        }
        let trimmed = piece.lower.trim();
        let depunct = trimmed.trim_end_matches(['.', '!']);
        if !piece.approx {
            for &phrase in EXACT_PURCHASE_LABELS {
                // unmetered: fixed compile-time phrase table
                if depunct == phrase {
                    return Some((piece.site, "this view looks like a hand-drawn StoreKit/Apple Pay purchase sheet"));
                }
            }
        }
        if trimmed.contains("tap a star to rate it on the app store") {
            return Some((piece.site, "this view looks like a hand-drawn App Store review prompt"));
        }
        // iOS ASWebAuthenticationSession alert format: `"<App>" Wants to Use "<domain>" to Sign In`
        if let Some(wants_idx) = trimmed.find("wants to use")
            && let Some(signin_rel) = trimmed.get(wants_idx..).and_then(|s| s.find("to sign in"))
        {
            let before = trimmed.get(..wants_idx).unwrap_or("");
            let between = trimmed
                .get(wants_idx..wants_idx.saturating_add(signin_rel))
                .unwrap_or("");
            if before.contains('"') && between.contains('"') {
                return Some((piece.site, "this view looks like a hand-drawn OAuth system alert"));
            }
        }
        if ((!piece.approx && trimmed == "google play") || trimmed.starts_with("google play "))
            && self.google_play_site.is_none()
        {
            self.google_play_site = Some(piece.site);
        }
        if !piece.approx
            && (trimmed == "1-tap buy" || trimmed == "one-tap buy" || trimmed == "1-tap subscribe")
        {
            self.has_play_buy_cta = true;
        }
        if !piece.approx
            && (trimmed == "turn on all" || trimmed == "allow all")
            && self.turn_on_all_site.is_none()
        {
            self.turn_on_all_site = Some(piece.site);
        }
        if !piece.approx
            && (trimmed == "allow" || trimmed == "don't allow" || trimmed == "dont allow" || trimmed == "cancel")
        {
            self.has_sheet_action = true;
        }
        if (!piece.approx && (trimmed == "health access" || trimmed == "apple health access"))
            || trimmed.contains("would like to access your health data")
        {
            if self.health_access_site.is_none() {
                self.health_access_site = Some(piece.site);
            }
        } else if (trimmed.contains("healthkit")
            || trimmed.contains("health connect")
            || trimmed.contains("apple health"))
            && self.health_brand_site.is_none()
        {
            self.health_brand_site = Some(piece.site);
        }
        None
    }

    fn combine(&self, other: &Self, _meter: &Meter) -> Self {
        Self {
            health_access_site: self.health_access_site.or(other.health_access_site),
            health_brand_site: self.health_brand_site.or(other.health_brand_site),
            turn_on_all_site: self.turn_on_all_site.or(other.turn_on_all_site),
            has_sheet_action: self.has_sheet_action || other.has_sheet_action,
            google_play_site: self.google_play_site.or(other.google_play_site),
            has_play_buy_cta: self.has_play_buy_cta || other.has_play_buy_cta,
        }
    }

    fn finish(&self) -> Option<Self::Hit> {
        if let (Some(access_site), Some(_)) = (self.health_access_site, self.turn_on_all_site) {
            return Some((
                access_site,
                "this view looks like a hand-drawn HealthKit/Health Connect permissions sheet",
            ));
        }
        if let (Some(brand_site), Some(_), true) =
            (self.health_brand_site, self.turn_on_all_site, self.has_sheet_action)
        {
            return Some((
                brand_site,
                "this view looks like a hand-drawn HealthKit/Health Connect permissions sheet",
            ));
        }
        if let (Some(play_site), true) = (self.google_play_site, self.has_play_buy_cta) {
            return Some((play_site, "this view looks like a hand-drawn Google Play purchase sheet"));
        }
        None
    }

    fn evidence_score(&self) -> u32 {
        u32::from(self.health_access_site.is_some())
            .saturating_add(u32::from(self.health_brand_site.is_some()))
            .saturating_add(u32::from(self.turn_on_all_site.is_some()))
            .saturating_add(u32::from(self.has_sheet_action))
            .saturating_add(u32::from(self.google_play_site.is_some()))
            .saturating_add(u32::from(self.has_play_buy_cta))
    }
}

pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    run_detector::<SheetSummary>(program, meter)
        .into_iter()
        .map(|(site, message)| Warned {
            file: site.file,
            at: site.span,
            kind: KIND,
            message: message.to_string(),
            fix: Cow::Borrowed(KIND.fix),
            write: None,
            also: Vec::new(),
        })
        .collect()
}
