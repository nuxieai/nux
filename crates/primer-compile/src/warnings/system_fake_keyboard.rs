//! `system.fake_keyboard`: warns when a view hand-draws a fake OS QWERTY soft
//! keyboard, iOS telephone keypad (`ABC`/`DEF`/… sublabels), or `"From Messages"`
//! OTP AutoFill bar instead of using `<input>` with `autofocus` / `autocomplete`.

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
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

const QWERTY_TOP_ROW: &[u8] = b"qwertyuiop";
const QWERTY_SEQ_CAP: usize = 32;
const TELEPHONE_SUBLABELS: &[&str] = &["abc", "def", "ghi", "jkl", "mno", "pqrs", "tuv", "wxyz"];

/// Fixed-size O(1)-clonable keyboard detector summary.
/// Tracks:
/// - `letter_mask`: bitmask of distinct single ASCII letters seen (`a`..`z`),
/// - `qwerty_seq`: first 32 deduplicated top-row QWERTY letters seen in view
///   order (enough to compute exact LCS against `qwertyuiop` in O(1)!),
/// - `phone_mask`: bitmask of distinct iOS telephone keypad sublabels (`abc`..`wxyz`),
/// - `from_messages_site` + `has_otp_code`: OTP AutoFill bar evidence.
#[derive(Clone, Default, PartialEq, Eq)]
struct KeyboardSummary {
    letter_mask: u32,
    qwerty_seq: [u8; QWERTY_SEQ_CAP],
    qwerty_len: u8,
    first_qwerty_site: Option<TextSite>,
    phone_mask: u8,
    first_phone_site: Option<TextSite>,
    from_messages_site: Option<TextSite>,
    has_otp_code: bool,
}

impl KeyboardSummary {
    fn push_qwerty_byte(&mut self, b: u8) {
        let len = usize::from(self.qwerty_len);
        if len > 0 && self.qwerty_seq.get(len.saturating_sub(1)).copied() == Some(b) {
            return;
        }
        if let Some(slot) = self.qwerty_seq.get_mut(len) {
            *slot = b;
            self.qwerty_len = self.qwerty_len.saturating_add(1);
        }
    }

    fn qwerty_lcs(&self) -> usize {
        let len = usize::from(self.qwerty_len);
        let seq = self.qwerty_seq.get(..len).unwrap_or(&[]);
        let mut dp = [0usize; 11];
        for &b in seq {
            // unmetered: fixed max 32-byte buffer
            let mut prev = 0usize;
            for (idx, &t) in QWERTY_TOP_ROW.iter().enumerate() {
                // unmetered: fixed 10-byte QWERTY_TOP_ROW
                let slot = idx.saturating_add(1);
                let saved = dp.get(slot).copied().unwrap_or(0);
                let next = if b == t {
                    prev.saturating_add(1)
                } else {
                    saved.max(dp.get(idx).copied().unwrap_or(0))
                };
                if let Some(cell) = dp.get_mut(slot) {
                    *cell = next;
                }
                prev = saved;
            }
        }
        dp.get(QWERTY_TOP_ROW.len()).copied().unwrap_or(0)
    }
}

impl Summary for KeyboardSummary {
    type Hit = (TextSite, &'static str);

    fn wants_button_metadata() -> bool {
        true
    }

    fn feed(&mut self, piece: &TextPiece, _meter: &Meter) -> Option<Self::Hit> {
        let trimmed = piece.lower.trim();
        if piece.kind == TextKind::Content {
            if trimmed == "from messages"
                || trimmed.starts_with("from messages\n")
                || trimmed
                    .strip_prefix("from messages ")
                    .is_some_and(looks_like_otp_digits)
            {
                if self.from_messages_site.is_none() {
                    self.from_messages_site = Some(piece.site);
                }
                if looks_like_otp_digits(trimmed) {
                    self.has_otp_code = true;
                    return Some((piece.site, "this view looks like a hand-drawn OS \"From Messages\" OTP AutoFill bar"));
                }
            } else if looks_like_otp_digits(trimmed) {
                self.has_otp_code = true;
            }
        }

        if let [b] = trimmed.as_bytes() {
            if b.is_ascii_lowercase() {
                let bit = b.saturating_sub(b'a');
                if bit < 26 {
                    self.letter_mask |= 1u32 << bit;
                }
                if QWERTY_TOP_ROW.contains(b) {
                    if self.first_qwerty_site.is_none() {
                        self.first_qwerty_site = Some(piece.site);
                    }
                    self.push_qwerty_byte(*b);
                }
            }
        } else if piece.kind == TextKind::Content {
            for (idx, &sub) in TELEPHONE_SUBLABELS.iter().enumerate() {
                // unmetered: fixed 8-entry phone keypad table
                if trimmed == sub {
                    if idx < 8 {
                        self.phone_mask |= 1u8 << idx;
                    }
                    if self.first_phone_site.is_none() {
                        self.first_phone_site = Some(piece.site);
                    }
                }
            }
        }
        None
    }

    fn combine(&self, other: &Self, _meter: &Meter) -> Self {
        let mut combined = self.clone();
        combined.letter_mask |= other.letter_mask;
        if combined.first_qwerty_site.is_none() {
            combined.first_qwerty_site = other.first_qwerty_site;
        }
        let other_len = usize::from(other.qwerty_len);
        for &b in other.qwerty_seq.get(..other_len).unwrap_or(&[]) {
            // unmetered: fixed max 32-byte buffer
            combined.push_qwerty_byte(b);
        }
        combined.phone_mask |= other.phone_mask;
        if combined.first_phone_site.is_none() {
            combined.first_phone_site = other.first_phone_site;
        }
        if combined.from_messages_site.is_none() {
            combined.from_messages_site = other.from_messages_site;
        }
        combined.has_otp_code = combined.has_otp_code || other.has_otp_code;
        combined
    }

    fn finish(&self) -> Option<Self::Hit> {
        if let (Some(site), true) = (self.from_messages_site, self.has_otp_code) {
            return Some((site, "this view looks like a hand-drawn OS \"From Messages\" OTP AutoFill bar"));
        }
        if self.letter_mask.count_ones() >= 15
            && self.qwerty_lcs() >= 6
            && let Some(site) = self.first_qwerty_site
        {
            return Some((site, "this view looks like a hand-drawn QWERTY soft keyboard"));
        }
        if self.phone_mask.count_ones() >= 4
            && let Some(site) = self.first_phone_site
        {
            return Some((site, "this view looks like a hand-drawn OS telephone keypad"));
        }
        None
    }
}

fn looks_like_otp_digits(text: &str) -> bool {
    let mut digits = 0usize;
    let mut has_non_code = false;
    for ch in text.chars() {
        // unmetered: bounded single label string
        if ch.is_ascii_digit() {
            digits = digits.saturating_add(1);
        } else if ch == ' ' || ch == '-' {
            continue;
        } else {
            has_non_code = true;
        }
    }
    if !has_non_code && (4..=8).contains(&digits) {
        return true;
    }
    let trailing_digits = text
        .split_whitespace()
        .filter(|tok| tok.chars().all(|c| c.is_ascii_digit()))
        .map(str::len)
        .sum::<usize>();
    (4..=8).contains(&trailing_digits)
}

pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    run_detector::<KeyboardSummary>(program, meter)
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
