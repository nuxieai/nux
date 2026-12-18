//! A line into tokens: names, numbers, lengths of time, times of day,
//! quoted text, colors and marks. The spellings it matches are in
//! [`crate::words`].

use crate::limits::MAX_NAME_BYTES;
use crate::refusals::{
    COLOR_FORM, Edit, LIMIT_DURATION, LIMIT_NAME_BYTES, LIMIT_NUMBER, NUMBER_INTO_WORD, SYNTAX_UNCLOSED, SYNTAX_UNEXPECTED, TEXT_ESCAPE,
    TEXT_TEMPLATE_IN_QUOTES, TEXT_ZERO_CHARACTER, TIME_OF_DAY_FORM,
};
use crate::syntax::{Pos, Refused, Span, Unit, along};
use crate::words;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    /// Letters, digits and `_`. A hyphen between two of them is part of
    /// the name, so `space-between` is one name. At most
    /// [`MAX_NAME_BYTES`] bytes: every name in a tree is read here.
    Name(String),
    Number(f64),
    /// A number with `%` straight after it.
    Percent(f64),
    /// A number with `rem` straight after it: a length that follows the
    /// person's text size.
    Rem(f64),
    /// A whole number with a unit straight after it: `14d`, `90s`.
    Duration(u32, Unit),
    /// A decimal time in seconds or milliseconds: `3.2s`, `400.5ms`.
    Time(f64, Unit),
    /// Two digits, `:` and two digits: `18:00`.
    TimeOfDay(u8, u8),
    /// Digits, `:` and digits that are no time of day, `25:99`, written
    /// straight after a choice's `?`, as written: refused as a time of day
    /// (`time_of_day.form`) unless the choice reads it as its value with
    /// the `:` written tight (`choice.colon_spaces`).
    MisreadTime(String),
    Text(String),
    Template(Vec<Piece>),
    /// `#` and its hex digits, as written.
    Color(String),
    Mark(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    /// The tokens inside `${ }`, and the place just past the last of them.
    Value(Vec<Placed>, Pos),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placed {
    pub token: Token,
    pub start: Pos,
    /// Just past its last character.
    pub end: Pos,
    /// Whether white space came before it.
    pub spaced: bool,
}

struct Reader {
    chars: Vec<char>,
    index: usize,
    at: Pos,
    /// Whether the text is a line's own, not a template's value: where a
    /// form from another language is given an edit.
    line: bool,
}

impl Reader {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.index.saturating_add(ahead)).copied()
    }

    fn take(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.index = self.index.saturating_add(1);
        if c == '\n' {
            self.at = Pos { line: self.at.line.saturating_add(1), column: 1 };
        } else {
            self.at.column = self.at.column.saturating_add(1);
        }
        Some(c)
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let mut taken = String::new();
        while let Some(c) = self.peek(0).filter(|c| keep(*c)) {
            taken.push(c);
            self.take();
        }
        taken
    }

    /// Whether `text` comes next.
    fn at(&self, text: &str) -> bool {
        text.chars().enumerate().all(|(ahead, c)| self.peek(ahead) == Some(c))
    }

    /// Whether the character `ahead` would carry on a name or a number.
    fn joins(&self, ahead: usize) -> bool {
        self.peek(ahead).is_some_and(in_name)
    }

    /// From `start` to here.
    fn since(&self, start: Pos) -> Span {
        Span::new(start, self.at)
    }

    /// Looks the character at `index`, which is at `at`, up among the
    /// forms from other languages ([`crate::foreign::character`]), where
    /// the reader would refuse it with `general`.
    fn foreign(&self, index: usize, at: Pos, general: Box<Refused>) -> Box<Refused> {
        crate::foreign::character(&self.chars, index, at, self.line, general)
    }

    /// From `start` to the end of the line here, not taking it.
    fn to_line_end(&self, start: Pos) -> Span {
        let rest = self.chars.get(self.index..).unwrap_or_default();
        let length = rest.iter().take_while(|c| **c != '\n').count();
        Span::new(start, along(self.at, u32::try_from(length).unwrap_or(u32::MAX)).end)
    }
}

/// The tokens of `text`, which starts at `start`, and the place just past
/// the last of them.
pub(crate) fn tokens(text: &str, start: Pos) -> Result<(Vec<Placed>, Pos), Box<Refused>> {
    tokens_of(text, start, true)
}

/// As [`tokens`]; `line` is whether `text` is a line's own text, not a
/// template's value.
fn tokens_of(text: &str, start: Pos, line: bool) -> Result<(Vec<Placed>, Pos), Box<Refused>> {
    let mut reader = Reader { chars: text.chars().collect(), index: 0, at: start, line };
    let mut placed = Vec::new();
    let mut spaced = false;
    let mut end = start;
    // Whether `match` is written before here, and how many braces read as
    // marks are open ([`brace`]).
    let mut matched = false;
    let mut braces = 0u32;
    while let Some(c) = reader.peek(0) {
        if skipped(c) {
            reader.take();
            spaced = true;
            continue;
        }
        let at = reader.at;
        let index = reader.index;
        if let Some(mark) = brace(&reader, c, matched, braces) {
            reader.take();
            braces = if mark == words::BRACE_OPEN { braces.saturating_add(1) } else { braces.saturating_sub(1) };
            end = reader.at;
            placed.push(Placed { token: Token::Mark(mark), start: at, end, spaced });
            spaced = false;
            continue;
        }
        let token = match token(&mut reader, c) {
            // A time of day refused straight after a choice's `?` is held
            // for the choice, which tells the two apart.
            Err(refused) if refused.id == TIME_OF_DAY_FORM.id && after_choice(&placed) && !reader.joins(0) => {
                Token::MisreadTime(reader.chars.get(index..reader.index).unwrap_or_default().iter().collect())
            }
            read => read?,
        };
        matched |= matches!(&token, Token::Name(name) if name == words::MATCH);
        end = reader.at;
        placed.push(Placed { token, start: at, end, spaced });
        spaced = false;
    }
    Ok((placed, end))
}

/// The brace `c`, next in `reader`, read as a mark: a `{` after `match`
/// on the text (`matched`) with more written after it on its line, and a
/// `}` while one so read is open (`open`). They hold the cases of a
/// `match` written as a value, `match picked { case some(p) => p, case
/// none => 0 }`. Any other brace is a block of another language, refused
/// as one ([`crate::foreign`]), and a `{` that ends its line is left to
/// [`crate::lines`].
fn brace(reader: &Reader, c: char, matched: bool, open: u32) -> Option<&'static str> {
    if c == '}' && open > 0 {
        return Some(words::BRACE_CLOSE);
    }
    if c != '{' || !matched {
        return None;
    }
    // unmetered: the white space after the brace, up to what is written
    // next on its line: each character looked at once
    let more = reader.chars.get(reader.index.saturating_add(1)..).unwrap_or_default().iter().take_while(|c| **c != '\n').any(|c| !skipped(*c));
    more.then_some(words::BRACE_OPEN)
}

/// Whether the last token read is a choice's `?`.
fn after_choice(placed: &[Placed]) -> bool {
    placed.last().is_some_and(|last| last.token == Token::Mark(words::OPTIONAL))
}

/// The refusal of a time of day written at `at` that is two digits, `:`
/// and two digits from `00:00` to `23:59` in no way.
pub(crate) fn time_of_day_form(at: Span) -> Box<Refused> {
    let form = format!("a time of day is two digits, `{}` and two digits, from `00{0}00` to `23{0}59`", words::CLOCK_MARK);
    Refused::new(TIME_OF_DAY_FORM, at, form)
}

/// The one bound on what names something, written at `at`: a name, or quoted
/// text that a step of a test looks up by (an element's `id`, an event,
/// a test's or an experiment's name), at most [`MAX_NAME_BYTES`] bytes, so
/// each lookup of it is bounded work. Refused where it is written, before
/// anything looks it up.
pub(crate) fn named(at: Span, text: &str) -> Result<(), Box<Refused>> {
    if text.len() > MAX_NAME_BYTES {
        let message = format!("a name is at most {MAX_NAME_BYTES} bytes, and this one is {} bytes", text.len());
        return Err(Refused::new(LIMIT_NAME_BYTES, at, message));
    }
    Ok(())
}

fn token(reader: &mut Reader, first: char) -> Result<Token, Box<Refused>> {
    let at = reader.at;
    if starts_name(first) {
        let name = name(reader);
        named(reader.since(at), &name)?;
        return Ok(Token::Name(name));
    }
    if first.is_ascii_digit() {
        return number(reader);
    }
    if first == words::QUOTE {
        let opened = reader.index;
        reader.take();
        let mut text = String::new();
        let mut held = Held::default();
        loop {
            let before = reader.at;
            let index = reader.index;
            match reader.take() {
                Some(c) if c == words::QUOTE => {
                    if held.first.is_none() {
                        return Ok(Token::Text(text));
                    }
                    return Err(template_in_quotes(reader, opened, at, &held, (before, index)));
                }
                Some(c) if c == words::ESCAPE => {
                    held.escaped = true;
                    text.push(escape(reader)?);
                }
                Some(c) if c == words::TEMPLATE_VALUE && reader.peek(0) == Some(words::TEMPLATE_VALUE_OPEN) => {
                    held.first = held.first.or(Some((before, index)));
                    held.open = true;
                    text.push(c);
                }
                Some(c) if c == words::TEMPLATE_VALUE_CLOSE && held.open => {
                    held.open = false;
                    held.closed = held.closed.or(Some((reader.at, reader.index)));
                    text.push(c);
                }
                Some(c) if c == words::TEMPLATE => {
                    held.backtick = true;
                    text.push(c);
                }
                Some('\0') => return Err(Refused::new(TEXT_ZERO_CHARACTER, reader.since(at), NO_ZERO)),
                Some(c) if c != '\n' => text.push(c),
                // From the quote to where the line ends.
                _ => return Err(Refused::new(SYNTAX_UNCLOSED, Span::new(at, before), "a quote opened here is never closed")),
            }
        }
    }
    if first == words::TEMPLATE {
        return template(reader);
    }
    if first == words::COLOR {
        let index = reader.index;
        reader.take();
        let digits = reader.take_while(|c| c.is_ascii_hexdigit());
        if !matches!(digits.len(), 3 | 4 | 6 | 8) || reader.joins(0) {
            let general = Refused::new(COLOR_FORM, reader.since(at), format!("a color is `{}` and 3, 4, 6 or 8 hex digits", words::COLOR));
            return Err(reader.foreign(index, at, general));
        }
        return Ok(Token::Color(format!("{}{digits}", words::COLOR)));
    }
    // A whole line that is a comment, or that starts with `--`, never
    // comes here ([`crate::lines`]), so `//` outside quotes is a comment
    // after code.
    if reader.at(words::COMMENT) {
        return Err(Refused::comment_after_code(reader.to_line_end(at)));
    }
    // Two dashes together outside quotes are never code: not a comment
    // after code, and not a minus of a negative. Any run of two or more
    // is refused over the whole run, inside a template's `${ }` too.
    if reader.at(words::DASHES) {
        let index = reader.index;
        reader.take_while(|c| c == '-');
        return Err(reader.foreign(index, at, Refused::dashes_in_code(reader.since(at))));
    }
    for mark in words::MARKS {
        if reader.at(mark) {
            for _ in mark.chars() {
                reader.take();
            }
            return Ok(Token::Mark(mark));
        }
    }
    Err(reader.foreign(reader.index, at, Refused::new(SYNTAX_UNEXPECTED, along(at, 1), format!("`{first}` means nothing here"))))
}

fn name(reader: &mut Reader) -> String {
    let length = name_length(reader.chars.get(reader.index..).unwrap_or_default());
    let mut name = String::new();
    for _ in 0..length {
        name.extend(reader.take());
    }
    name
}

/// Whether the tokens pass over this character between tokens: any
/// whitespace, not only the spaces and tabs of indentation. The one rule
/// for it: every place that reads a line's first word past what the
/// tokens skip asks it ([`past_skipped`]).
pub(crate) fn skipped(c: char) -> bool {
    c.is_whitespace()
}

/// `text` past the characters the tokens skip at its start ([`skipped`]).
pub(crate) fn past_skipped(text: &str) -> &str {
    text.trim_start_matches(skipped)
}

/// Whether a name starts with this character: a letter or `_`.
pub(crate) fn starts_name(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

/// Whether a name carries on with this character, and a number, unit or
/// color is run into by it: a letter, a digit or `_`.
pub(crate) fn in_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// How many characters of `chars` the name they start with takes: none
/// when they do not start one. Letters, digits and `_`, and a hyphen
/// between two of them, so `else-reset` is one name and `else;` starts
/// with the name `else`. The one rule for where a name ends: the tokens
/// read names by it, and every other place that asks what a line's first
/// word is, or whether a word is written, asks it. Bounded by the name.
pub(crate) fn name_length(chars: &[char]) -> usize {
    if !chars.first().copied().is_some_and(starts_name) {
        return 0;
    }
    let mut length = 0usize;
    loop {
        length = length.saturating_add(chars.get(length..).unwrap_or_default().iter().take_while(|c| in_name(**c)).count());
        let next = |ahead: usize| chars.get(length.saturating_add(ahead)).copied();
        if next(0) != Some(words::NAME_JOIN) || !next(1).is_some_and(char::is_alphanumeric) {
            return length;
        }
        length = length.saturating_add(1);
    }
}

/// The name `text` starts with, by [`name_length`]; empty when it starts
/// with none.
pub(crate) fn leading_name(text: &str) -> &str {
    let chars: Vec<char> = text.chars().take_while(|c| in_name(*c) || *c == words::NAME_JOIN).collect();
    let length = name_length(&chars);
    let bytes: usize = chars.iter().take(length).map(|c| c.len_utf8()).sum();
    text.get(..bytes).unwrap_or_default()
}

fn number(reader: &mut Reader) -> Result<Token, Box<Refused>> {
    let at = reader.at;
    let mut digits = reader.take_while(|c| c.is_ascii_digit());
    if let Some(time) = time_of_day(reader, &digits, at)? {
        return Ok(time);
    }
    if reader.peek(0) == Some(words::DECIMAL_POINT) && reader.peek(1).is_some_and(|c| c.is_ascii_digit()) {
        reader.take();
        digits.push(words::DECIMAL_POINT);
        digits.push_str(&reader.take_while(|c| c.is_ascii_digit()));
    }
    let whole = !digits.contains(words::DECIMAL_POINT);
    for (suffix, unit) in words::UNITS {
        let length = suffix.chars().count();
        if whole && reader.at(suffix) && !reader.joins(length) {
            for _ in 0..length {
                reader.take();
            }
            let Ok(count) = digits.parse::<u32>() else {
                let message = format!("a length of time counts at most {} of its unit, and this one is written with {} digits", u32::MAX, digits.len());
                return Err(Refused::new(LIMIT_DURATION, reader.since(at), message));
            };
            return Ok(Token::Duration(count, *unit));
        }
        if !whole && matches!(unit, Unit::Milliseconds | Unit::Seconds) && reader.at(suffix) && !reader.joins(length) {
            for _ in 0..length {
                reader.take();
            }
            return finite(reader, &digits, at).map(|value| Token::Time(value, *unit));
        }
    }
    if reader.peek(0).is_some_and(|c| c.is_alphabetic() || c == '_') {
        // The number and the word it runs into.
        let word = reader.take_while(|c| c.is_alphanumeric() || c == '_');
        // A unit of CSS that means a point: a length is a bare number of
        // points, so the number alone is what was meant.
        if words::POINT_UNITS.contains(&word.as_str()) {
            let message = format!("a length is a bare number of points, with no unit: `{digits}{word}` is `{digits}`");
            let mut refused = Refused::new(NUMBER_INTO_WORD, reader.since(at), message);
            refused.write = Some(Edit { at: reader.since(at), text: digits });
            return Err(refused);
        }
        if word == words::REM {
            return finite(reader, &digits, at).map(Token::Rem);
        }
        // A unit of CSS that is a share of a font's size: nothing here is
        // sized by its own font, so no edit says what was meant.
        if words::FONT_UNITS.contains(&word.as_str()) {
            let message = format!(
                "`{digits}{word}` is not a length here: a length is a number of points, `24`, or a number of the person's text size in quotes, `{}{digits}{}{0}`",
                words::QUOTE,
                words::REM
            );
            return Err(Refused::new(NUMBER_INTO_WORD, reader.since(at), message));
        }
        return Err(Refused::new(NUMBER_INTO_WORD, reader.since(at), "a number runs straight into a word"));
    }
    let value = finite(reader, &digits, at)?;
    if reader.peek(0) == Some(primer_plan::property::words::PERCENT) {
        reader.take();
        return Ok(Token::Percent(value));
    }
    Ok(Token::Number(value))
}

/// The number `digits` writes, digits with at most one point between
/// them, which always parse: what does not is past the largest number
/// held, as one that parses to infinity, and is refused.
fn finite(reader: &Reader, digits: &str, at: Pos) -> Result<f64, Box<Refused>> {
    let value: f64 = digits.parse().unwrap_or(f64::INFINITY);
    if !value.is_finite() {
        let before_point = digits.split(words::DECIMAL_POINT).next().unwrap_or_default().len();
        let message = format!("a number is at most about 1.8 × 10^308, and this one has {before_point} digits before its point");
        return Err(Refused::new(LIMIT_NUMBER, reader.since(at), message));
    }
    Ok(value)
}

/// `18:00`, when the two digits just read are followed by `:` and two more.
fn time_of_day(reader: &mut Reader, hour: &str, at: Pos) -> Result<Option<Token>, Box<Refused>> {
    let minute_digits = reader.peek(1).is_some_and(|c| c.is_ascii_digit()) && reader.peek(2).is_some_and(|c| c.is_ascii_digit());
    if reader.peek(0) != Some(words::CLOCK_MARK) || !minute_digits {
        return Ok(None);
    }
    reader.take();
    let minute = reader.take_while(|c| c.is_ascii_digit());
    if hour.len() != 2 || minute.len() != 2 || reader.joins(0) {
        return Err(time_of_day_form(reader.since(at)));
    }
    match (hour.parse::<u8>(), minute.parse::<u8>()) {
        (Ok(hour), Ok(minute)) if hour < 24 && minute < 60 => Ok(Some(Token::TimeOfDay(hour, minute))),
        _ => Err(time_of_day_form(reader.since(at))),
    }
}

/// What quoted text holds that decides how a `${` in it is refused: each
/// a place and the index of its character.
#[derive(Default)]
struct Held {
    /// The `$` of the first `${`.
    first: Option<(Pos, usize)>,
    /// Just past the `}` that closes the first `${`.
    closed: Option<(Pos, usize)>,
    /// Whether a `${` is open: read, and its `}` not yet.
    open: bool,
    /// Whether the text holds an escape anywhere in it.
    escaped: bool,
    /// Whether the text holds a backtick, which ends a template.
    backtick: bool,
}

/// Quoted text that holds `${`, which shows as those characters, refused
/// once however many it holds (`text.template_in_quotes`): over its first
/// `${` to the `}` that closes it, or to the end of the text. The quote
/// opened at `opened`, which is at `at`, and closed at `close`, the place
/// and index of the closing quote.
///
/// The edit writes the same text between backticks, which reads each
/// `${ }` as a value. It is given only where the text is plain, read from
/// the text alone: it holds no backtick, which ends a template; no escape
/// anywhere, so what the author meant by one (inside a `${ }` a template
/// reads the `\` as code; before or after it, `\$` may have been meant
/// for the `${` itself) is never guessed; every `${` is closed, as a
/// template's must be; and the text is a line's own, not inside a
/// template's `${ }`, where a backtick ends the template. Otherwise there
/// is no edit, and the fix says both ways.
fn template_in_quotes(reader: &Reader, opened: usize, at: Pos, held: &Held, close: (Pos, usize)) -> Box<Refused> {
    let (start, from) = held.first.unwrap_or(close);
    let (end, to) = held.closed.unwrap_or(close);
    let written = |from: usize, to: usize| -> String { reader.chars.get(from..to).unwrap_or_default().iter().collect() };
    let region = written(from, to);
    let message = if region.len() <= MAX_NAME_BYTES {
        format!("quoted text is shown as written, so `{region}` shows as those characters; a template is written between backticks")
    } else {
        "quoted text is shown as written, so its `${…}` shows as those characters; a template is written between backticks".to_string()
    };
    let mut refused = Refused::new(TEXT_TEMPLATE_IN_QUOTES, Span::new(start, end), message);
    let alike = reader.line && !held.backtick && !held.escaped && !held.open;
    if alike {
        let inner = written(opened.saturating_add(1), close.1);
        let text = format!("{0}{inner}{0}", words::TEMPLATE);
        refused.write = Some(Edit { at: Span::new(at, reader.at), text });
    }
    refused
}

/// Text is handed to places that end it at the character numbered 0, so
/// no text holds one.
const NO_ZERO: &str = "text holds no character numbered 0";

/// The character after an escape, which is already taken: refused from
/// the escape to the character after it, on its line.
fn escape(reader: &mut Reader) -> Result<char, Box<Refused>> {
    let at = reader.at;
    let escape = Pos::new(at.line, at.column.saturating_sub(1).max(1));
    let found = reader.take();
    let end = if found.is_some_and(|c| c != '\n') { reader.at } else { at };
    words::ESCAPES
        .iter()
        .find(|(written, _)| Some(*written) == found)
        .map(|(_, means)| *means)
        .ok_or_else(|| {
            let after: Vec<String> = words::ESCAPES.iter().map(|(written, _)| written.to_string()).collect();
            let after: Vec<&str> = after.iter().map(String::as_str).collect();
            Refused::new(TEXT_ESCAPE, Span::new(escape, end), format!("after `{}` comes {}", words::ESCAPE, words::either(&after)))
        })
}

fn template(reader: &mut Reader) -> Result<Token, Box<Refused>> {
    let at = reader.at;
    // From the backtick to where it is found unclosed: the end of the
    // line, or a backtick inside `${ }`.
    let unclosed = |end: Pos| Refused::new(SYNTAX_UNCLOSED, Span::new(at, end), "a template opened here is never closed");
    reader.take();
    let mut pieces = Vec::new();
    let mut text = String::new();
    loop {
        let before = reader.at;
        match reader.take() {
            Some(c) if c == words::TEMPLATE => break,
            Some(c) if c == words::ESCAPE => text.push(escape(reader)?),
            Some(c) if c == words::TEMPLATE_VALUE && reader.peek(0) == Some(words::TEMPLATE_VALUE_OPEN) => {
                reader.take();
                if !text.is_empty() {
                    pieces.push(Piece::Text(std::mem::take(&mut text)));
                }
                let start = reader.at;
                let mut inner = String::new();
                let mut quoted = false;
                // Whether `match` is written in the value, the word read
                // last, and how many braces after a `match` are open: its
                // cases' closing brace does not end the value ([`brace`]).
                let (mut matched, mut word) = (false, String::new());
                let mut braces = 0u32;
                loop {
                    match reader.peek(0) {
                        Some(c) if c == words::TEMPLATE_VALUE_CLOSE && !quoted && braces == 0 => break,
                        Some(c) if c == words::TEMPLATE && !quoted => return Err(unclosed(reader.at)),
                        Some('\n') | None => return Err(unclosed(reader.at)),
                        Some(c) => {
                            if !quoted && (c.is_alphanumeric() || c == '_') {
                                word.push(c);
                            } else {
                                matched |= word == words::MATCH;
                                word.clear();
                            }
                            if c == words::TEMPLATE_VALUE_OPEN && !quoted && matched {
                                braces = braces.saturating_add(1);
                            } else if c == words::TEMPLATE_VALUE_CLOSE && !quoted {
                                braces = braces.saturating_sub(1);
                            }
                            inner.push(c);
                            reader.take();
                            if c == words::QUOTE {
                                quoted = !quoted;
                            } else if c == words::ESCAPE && quoted {
                                inner.extend(reader.take());
                            }
                        }
                    }
                }
                let (value, end) = tokens_of(&inner, start, false)?;
                reader.take();
                pieces.push(Piece::Value(value, end));
            }
            Some('\0') => return Err(Refused::new(TEXT_ZERO_CHARACTER, reader.since(at), NO_ZERO)),
            Some(c) if c != '\n' => text.push(c),
            _ => return Err(unclosed(before)),
        }
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Ok(Token::Template(pieces))
}
