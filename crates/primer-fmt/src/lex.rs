//! Lossless raw-lexeme Primer tokenizer for canonical spacing and wrapping.

/// Classification of a raw Primer token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokKind {
    /// Identifier or hyphenated name (`foo`, `space-between`, `border-radius`).
    Name,
    /// Numeric literal, optionally with unit/dimensions (`12`, `3.14`, `50%`,
    /// `1.2rem`, `400.5ms`, `14d`, `390x844`).
    Number,
    /// Two-digit time of day (`18:00`).
    TimeOfDay,
    /// Double-quoted string literal (`"..."`), raw lexeme including quotes.
    String,
    /// Backtick template literal (`` `...${...}...` ``).
    Template,
    /// Hex color literal (`#fff`, `#171717`).
    Color,
    /// Punctuation or operator mark (`=>`, `?.`, `??`, `==`, `(`, `=`, ...).
    Mark,
}

/// One token preserving its exact source spelling and whether whitespace
/// appeared immediately before it in the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawToken {
    pub kind: TokKind,
    pub text: String,
    pub had_space_before: bool,
}

const MULTI_MARKS: &[&str] = &[
    "::", "=>", "?.", "??", "==", "!=", "<=", ">=", "&&", "||", "->", "..",
];

/// Tokenizes one Primer code string into lossless [`RawToken`]s.
/// Returns `None` if an unclosed string/template or unknown bare control char
/// prevents safe lexing.
pub(crate) fn tokenize(text: &str) -> Option<Vec<RawToken>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut had_space = false;

    while let Some(&c) = chars.get(i) {
        if c.is_whitespace() {
            had_space = true;
            i = i.saturating_add(1);
            continue;
        }

        // Double-quoted string.
        if c == '"' {
            let start = i;
            i = i.saturating_add(1);
            let mut closed = false;
            while let Some(&ch) = chars.get(i) {
                if ch == '\\' {
                    i = i.saturating_add(2);
                    continue;
                }
                if ch == '"' {
                    i = i.saturating_add(1);
                    closed = true;
                    break;
                }
                i = i.saturating_add(1);
            }
            if !closed {
                return None;
            }
            let raw: String = chars.get(start..i)?.iter().collect();
            tokens.push(RawToken {
                kind: TokKind::String,
                text: raw,
                had_space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Backtick template literal with nested `${...}` expressions.
        if c == '`' {
            let start = i;
            i = i.saturating_add(1);
            let mut closed = false;
            while let Some(&ch) = chars.get(i) {
                if ch == '\\' {
                    i = i.saturating_add(2);
                    continue;
                }
                if ch == '`' {
                    i = i.saturating_add(1);
                    closed = true;
                    break;
                }
                if ch == '$' && chars.get(i.saturating_add(1)) == Some(&'{') {
                    i = i.saturating_add(2);
                    let mut depth = 1usize;
                    let mut in_quote = false;
                    while let Some(&inner) = chars.get(i) {
                        if in_quote {
                            if inner == '\\' {
                                i = i.saturating_add(2);
                                continue;
                            }
                            if inner == '"' {
                                in_quote = false;
                            }
                        } else {
                            match inner {
                                '"' => in_quote = true,
                                '{' => depth = depth.saturating_add(1),
                                '}' => {
                                    depth = depth.saturating_sub(1);
                                    if depth == 0 {
                                        i = i.saturating_add(1);
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        i = i.saturating_add(1);
                    }
                    continue;
                }
                i = i.saturating_add(1);
            }
            if !closed {
                return None;
            }
            let raw: String = chars.get(start..i)?.iter().collect();
            tokens.push(RawToken {
                kind: TokKind::Template,
                text: raw,
                had_space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Hex color literal `#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa`.
        if c == '#' {
            let start = i;
            i = i.saturating_add(1);
            while chars.get(i).is_some_and(|ch| ch.is_ascii_hexdigit()) {
                i = i.saturating_add(1);
            }
            let raw: String = chars.get(start..i)?.iter().collect();
            tokens.push(RawToken {
                kind: TokKind::Color,
                text: raw,
                had_space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Numbers, times of day (`18:00`), percentages (`50%`), `rem`,
        // durations (`14d`, `400.5ms`), and test sizes (`390x844`).
        if c.is_ascii_digit() {
            let start = i;
            while chars.get(i).is_some_and(|ch| ch.is_ascii_digit()) {
                i = i.saturating_add(1);
            }
            // Check `HH:MM` time of day (exact 2 digits, `:`, exact 2 digits,
            // not joined to another identifier char).
            let digit_count = i.saturating_sub(start);
            if digit_count == 2
                && chars.get(i) == Some(&':')
                && chars.get(i.saturating_add(1)).is_some_and(|ch| ch.is_ascii_digit())
                && chars.get(i.saturating_add(2)).is_some_and(|ch| ch.is_ascii_digit())
                && !chars
                    .get(i.saturating_add(3))
                    .is_some_and(|ch| ch.is_alphanumeric() || *ch == '_')
            {
                let hh: u8 = chars
                    .get(start..i)?
                    .iter()
                    .collect::<String>()
                    .parse()
                    .unwrap_or(99);
                let mm: u8 = chars
                    .get(i.saturating_add(1)..i.saturating_add(3))?
                    .iter()
                    .collect::<String>()
                    .parse()
                    .unwrap_or(99);
                if hh < 24 && mm < 60 {
                    i = i.saturating_add(3);
                    let raw: String = chars.get(start..i)?.iter().collect();
                    tokens.push(RawToken {
                        kind: TokKind::TimeOfDay,
                        text: raw,
                        had_space_before: had_space,
                    });
                    had_space = false;
                    continue;
                }
            }
            // Decimal fraction.
            if chars.get(i) == Some(&'.')
                && chars
                    .get(i.saturating_add(1))
                    .is_some_and(|ch| ch.is_ascii_digit())
            {
                i = i.saturating_add(1);
                while chars.get(i).is_some_and(|ch| ch.is_ascii_digit()) {
                    i = i.saturating_add(1);
                }
            }
            // Attached unit (`%`, `rem`, `ms`, `s`, `m`, `h`, `d`, `w`, or `390x844`).
            if chars.get(i) == Some(&'%') {
                i = i.saturating_add(1);
            } else if chars
                .get(i)
                .is_some_and(|ch| ch.is_alphabetic() || *ch == '_')
            {
                while chars
                    .get(i)
                    .is_some_and(|ch| ch.is_alphanumeric() || *ch == '_')
                {
                    i = i.saturating_add(1);
                }
            }
            let raw: String = chars.get(start..i)?.iter().collect();
            tokens.push(RawToken {
                kind: TokKind::Number,
                text: raw,
                had_space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Identifiers / hyphenated names (matching `primer_map::span::name_length`:
        // letters/underscore followed by letters/digits/underscore or single
        // `-` joined to an alphanumeric/underscore).
        if c.is_alphabetic() || c == '_' {
            let start = i;
            i = i.saturating_add(1);
            while let Some(&ch) = chars.get(i) {
                if ch.is_alphanumeric() || ch == '_' {
                    i = i.saturating_add(1);
                } else if ch == '-'
                    && chars
                        .get(i.saturating_add(1))
                        .is_some_and(|next| next.is_alphanumeric() || *next == '_')
                {
                    i = i.saturating_add(1);
                } else {
                    break;
                }
            }
            let raw: String = chars.get(start..i)?.iter().collect();
            tokens.push(RawToken {
                kind: TokKind::Name,
                text: raw,
                had_space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Multi-character marks.
        let mut matched_multi = None;
        for &mark in MULTI_MARKS {
            let len = mark.chars().count();
            if chars
                .get(i..i.saturating_add(len))
                .is_some_and(|slice| slice.iter().copied().eq(mark.chars()))
            {
                matched_multi = Some((mark, len));
                break;
            }
        }
        if let Some((mark, len)) = matched_multi {
            i = i.saturating_add(len);
            tokens.push(RawToken {
                kind: TokKind::Mark,
                text: mark.to_owned(),
                had_space_before: had_space,
            });
            had_space = false;
            continue;
        }

        // Single-character mark.
        i = i.saturating_add(1);
        tokens.push(RawToken {
            kind: TokKind::Mark,
            text: c.to_string(),
            had_space_before: had_space,
        });
        had_space = false;
    }

    Some(tokens)
}

/// Formats interpolated `${...}` expressions inside a backtick template literal
/// while leaving surrounding literal text verbatim.
pub(crate) fn format_template_literal(
    raw: &str,
    format_expr: impl Fn(&str) -> String,
) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.first() != Some(&'`') || chars.last() != Some(&'`') || chars.len() < 2 {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    out.push('`');
    let end = chars.len().saturating_sub(1);
    let mut i = 1usize;
    while i < end {
        let Some(&ch) = chars.get(i) else {
            break;
        };
        if ch == '\\' {
            out.push(ch);
            if let Some(&escaped) = chars.get(i.saturating_add(1)) {
                out.push(escaped);
                i = i.saturating_add(2);
            } else {
                i = i.saturating_add(1);
            }
            continue;
        }
        if ch == '$' && chars.get(i.saturating_add(1)) == Some(&'{') {
            i = i.saturating_add(2);
            let expr_start = i;
            let mut depth = 1usize;
            let mut in_quote = false;
            while i < end {
                let Some(&inner) = chars.get(i) else {
                    break;
                };
                if in_quote {
                    if inner == '\\' {
                        i = i.saturating_add(2);
                        continue;
                    }
                    if inner == '"' {
                        in_quote = false;
                    }
                } else {
                    match inner {
                        '"' => in_quote = true,
                        '{' => depth = depth.saturating_add(1),
                        '}' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                i = i.saturating_add(1);
            }
            let expr_raw: String = chars
                .get(expr_start..i)
                .unwrap_or_default()
                .iter()
                .collect();
            out.push_str("${");
            out.push_str(&format_expr(&expr_raw));
            out.push('}');
            if i < end && chars.get(i) == Some(&'}') {
                i = i.saturating_add(1);
            }
            continue;
        }
        out.push(ch);
        i = i.saturating_add(1);
    }
    out.push('`');
    out
}
