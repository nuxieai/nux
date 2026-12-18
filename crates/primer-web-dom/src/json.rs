//! Minimal zero-dependency JS/JSON literal escaping helpers.

use core::fmt::Write as _;

/// Formats a Rust string as a double-quoted JS / JSON string literal.
pub fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            // Escape U+2028 / U+2029 and HTML-breaking `<` for safe inline JS embedding.
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Formats a finite `f64` as a clean JS numeric literal (`-0.0` -> `0`).
pub fn js_number(n: f64) -> String {
    if !n.is_finite() || n == 0.0 {
        return "0".to_owned();
    }
    format!("{n}")
}

/// Formats an engine `0xAARRGGBB` color as CSS hex (`#rrggbb`) or `rgba(...)`.
pub fn css_color(argb: u32) -> String {
    let a = (argb >> 24) & 0xff;
    let r = (argb >> 16) & 0xff;
    let g = (argb >> 8) & 0xff;
    let b = argb & 0xff;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        let alpha = (f64::from(a) / 255.0 * 1000.0).round() / 1000.0;
        format!("rgba({r}, {g}, {b}, {alpha})")
    }
}

/// Sanitizes arbitrary text for safe single-line JS comments by stripping line
/// terminators (`\n`, `\r`, U+2028, U+2029).
pub fn sanitize_js_comment(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => ' ',
            other => other,
        })
        .collect()
}
