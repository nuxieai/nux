//! `system.fake_keyboard`: warns when a view hand-draws a fake OS QWERTY soft
//! keyboard, iOS telephone keypad (`ABC`/`DEF`/… sublabels), or `"From Messages"`
//! OTP AutoFill bar instead of using `<input>` with `autofocus` / `autocomplete`.

use std::borrow::Cow;
use std::collections::BTreeSet;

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

pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let mut warned = Vec::new();
    for component in meter.each(&program.components) {
        if program.files.get(component.file.0).is_some_and(|file| file.shipped) {
            continue;
        }
        let branches = collect_visible_branches(program, component, meter);
        for branch in meter.each(&branches) {
            if let Some((span, message)) = detect_fake_keyboard(branch, meter) {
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

fn detect_fake_keyboard(texts: &[CollectedText], meter: &Meter) -> Option<(Span, &'static str)> {
    let mut single_letters_seq: Vec<u8> = Vec::new();
    let mut single_letters_set = BTreeSet::new();
    let mut first_qwerty_span: Option<Span> = None;
    let mut phone_sublabels = BTreeSet::new();
    let mut first_phone_span: Option<Span> = None;
    let mut from_messages_span: Option<Span> = None;
    let mut has_otp_code = false;

    for item in meter.each(texts) {
        let trimmed = item.lower.trim();
        if trimmed == "from messages"
            || trimmed.starts_with("from messages\n")
            || (trimmed.starts_with("from messages ") && looks_like_otp_digits(&trimmed[14..]))
        {
            if from_messages_span.is_none() {
                from_messages_span = Some(item.span);
            }
            if looks_like_otp_digits(trimmed) {
                has_otp_code = true;
            }
        } else if looks_like_otp_digits(trimmed) {
            has_otp_code = true;
        }

        if let [b] = trimmed.as_bytes() {
            if b.is_ascii_alphabetic() {
                single_letters_seq.push(*b);
                single_letters_set.insert(*b);
                if first_qwerty_span.is_none() && QWERTY_TOP_ROW.contains(b) {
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

    if let (Some(span), true) = (from_messages_span, has_otp_code) {
        return Some((span, "this view looks like a hand-drawn OS \"From Messages\" OTP AutoFill bar"));
    }

    // Require QWERTY top-row ordering (subsequence of `qwertyuiop` >= 6), which
    // rejects alphabetical A–Z indexes (whose longest subsequence in `qwertyuiop` is 4).
    if single_letters_set.len() >= 15
        && lcs_len(&single_letters_seq, QWERTY_TOP_ROW, meter) >= 6
        && let Some(span) = first_qwerty_span
    {
        return Some((span, "this view looks like a hand-drawn QWERTY soft keyboard"));
    }

    if phone_sublabels.len() >= 4 && let Some(span) = first_phone_span {
        return Some((span, "this view looks like a hand-drawn OS telephone keypad"));
    }

    None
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
    // Also detect "from messages\n482 910" or "from messages 482910" inline strings.
    let trailing_digits = text
        .split_whitespace()
        .filter(|tok| tok.chars().all(|c| c.is_ascii_digit()))
        .map(str::len)
        .sum::<usize>();
    (4..=8).contains(&trailing_digits)
}

fn lcs_len(seq: &[u8], target: &[u8], meter: &Meter) -> usize {
    let mut dp = [0usize; 11]; // target is QWERTY_TOP_ROW (len 10)
    for &b in meter.each(seq) {
        let mut prev = 0usize;
        for (idx, &t) in target.iter().enumerate() {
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
    dp.get(target.len()).copied().unwrap_or(0)
}
