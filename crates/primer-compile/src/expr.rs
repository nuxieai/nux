//! Tokens into expressions, types and attributes.
//!
//! Loosest to tightest: `c ? a : b`, `??`, `or`, `and`, `not`, the
//! comparisons (one per expression, no chains), `+ -`, `* / %`, a leading
//! `-`, then `.field`, `?.field`, `[index]` and a call. Each value of
//! `c ? a : b` is a whole expression, so `a ? b : c ? d : e` chooses
//! `b`, or else `c ? d : e`. A value that starts with `if` is refused
//! (`value.if_then`), with an edit that writes it with `?` and `:`.
//!
//! An attribute's value and a tag's content are a *term*: everything from
//! the leading `-` down. Anything looser goes in brackets, which is how a
//! line of `name=value` pairs is read without separators.

use crate::syntax::{
    Argument, Attribute, Case, CaseMark, CaseWritten, Chooser, Comment, Duration, Expr, ExprKind, Field, IfCaseHead, Name, Operator, Parameter, Pattern, Pos, Refused, Rule,
    SideAt, Span, TemplatePart, Text, TimeOfDay, Type, TypeKind, along,
};
use crate::foreign::Side;
use crate::limits::MAX_DEPTH;
use crate::refusals::{CHOICE_COLON_SPACES, Edit, Kind, OPTION_NESTED, PARAMETER_REST, Remedy, SYNTAX_AFTER_END, SYNTAX_EXPECTED, SYNTAX_UNCLOSED, VALUE_IF_THEN, Written};
use std::cell::OnceCell;
use std::rc::Rc;
use crate::tokens::{Piece, Placed, Token, time_of_day_form, tokens};
use crate::words;

/// A tree and how many levels deep it goes.
pub(crate) struct Tall<T> {
    pub value: T,
    pub height: usize,
    /// Whether this expression was directly enclosed in parentheses `(...)`.
    pub parenthesized: bool,
}

/// The height of a node whose parts go `heights` deep, or a refusal at
/// `at`, the text of the node, when that would pass [`MAX_DEPTH`]. Every
/// node with parts is made only after this check.
pub(crate) fn over(at: Span, heights: &[usize]) -> Read<usize> {
    let height = heights.iter().copied().max().unwrap_or(0).saturating_add(1);
    if height > MAX_DEPTH { Err(Refused::too_deep(at)) } else { Ok(height) }
}

/// A name, a number or anything else with no parts.
const LEAF: usize = 1;

pub(crate) struct Cursor {
    tokens: Vec<Placed>,
    index: usize,
    /// Just past the last token of the text.
    end: Pos,
    /// Just past the last token taken.
    last: Pos,
    /// How many expressions, terms and types are being read one inside
    /// another.
    depth: usize,
    /// The token where the last type read started, or the one straight
    /// after it once it was read: a mark refused there is looked up among
    /// the marks of a type ([`crate::foreign::Found::TypeMark`]).
    type_at: usize,
    /// Which of the two `type_at` is: where the type starts
    /// ([`Side::BeforeValue`]) or straight after it ([`Side::AfterValue`]).
    type_side: Side,
    /// The text the tokens were read from, and where it starts: what the
    /// edit of a value written with `if` copies ([`Cursor::if_value`]).
    source: Rc<str>,
    origin: Pos,
    /// Where each place of [`Cursor::source`] is in it, in bytes, worked
    /// out the first time a place is asked for, and shared with the
    /// cursor of each template value read inside it.
    offsets: Rc<OnceCell<Offsets>>,
    /// The comments among the lines a bracket carries the text on over,
    /// which [`Cursor::source`] holds as empty lines: an edit put back
    /// in place of that text writes each where it was
    /// ([`Cursor::rewritten`]).
    comments: Rc<[Comment]>,
    /// The words of each value written with `if` read so far inside the
    /// outermost one being read, and how many are being read one inside
    /// another.
    chosen: Vec<IfWords>,
    within_if: usize,
    /// Whether the next token, straight after a choice's `?`, may be
    /// read as a time of day though it is none ([`Token::MisreadTime`]),
    /// for the choice to say what it is ([`Cursor::expression_within`]).
    misread_ok: bool,
}

/// Where a value written `if c then a else b` has its words: from `if` to
/// the first token of its condition, `then` and `else`; and its
/// condition, when that is itself a choice, which its edit puts in
/// brackets.
struct IfWords {
    leading: Span,
    then: Span,
    otherwise: Span,
    chosen_condition: Option<Span>,
}

/// Where each place of a text is in it, in bytes ([`Cursor::bytes_at`]),
/// found in one walk of the text.
struct Offsets {
    /// Where each character starts, and the text's length after the last.
    chars: Vec<usize>,
    /// Where each line starts among [`Self::chars`], from the first.
    lines: Vec<usize>,
}

impl Offsets {
    fn of(source: &str) -> Self {
        let mut chars = Vec::with_capacity(source.len().saturating_add(1));
        let mut lines = vec![0];
        for (index, c) in source.char_indices() { // unmetered: one walk of the text, once for its cursor, bounded by the file's size limit
            chars.push(index);
            if c == '\n' {
                lines.push(chars.len());
            }
        }
        chars.push(source.len());
        Self { chars, lines }
    }

    /// Where `place` is, in bytes, in the text that starts at `origin`,
    /// counted as the tokens count places: a line break starts the next
    /// line at column 1. `None` when it is not in the text.
    fn byte(&self, origin: Pos, place: Pos) -> Option<usize> {
        let line = usize::try_from(place.line.checked_sub(origin.line)?).ok()?;
        let first = if line == 0 { origin.column } else { 1 };
        let along = usize::try_from(place.column.checked_sub(first)?).ok()?;
        let start = *self.lines.get(line)?;
        // The last place on a line is its line break, or the text's end.
        let last = self.lines.get(line.saturating_add(1)).map_or(self.chars.len(), |next| *next).checked_sub(1)?;
        let index = start.checked_add(along).filter(|index| *index <= last)?;
        self.chars.get(index).copied()
    }
}

pub(crate) type Read<T> = Result<T, Box<Refused>>;

impl Cursor {
    pub fn of(text: &str, start: Pos) -> Read<Self> {
        let (tokens, end) = tokens(text, start)?;
        Ok(Self {
            tokens,
            index: 0,
            end,
            last: start,
            depth: 0,
            type_at: usize::MAX,
            type_side: Side::BeforeValue,
            source: Rc::from(text),
            origin: start,
            offsets: Rc::new(OnceCell::new()),
            comments: Rc::from([]),
            chosen: Vec::new(),
            within_if: 0,
            misread_ok: false,
        })
    }

    /// The cursor, with the comments among the lines its text is carried
    /// on over, those past the line it starts on: the reader's line
    /// holds each as an empty line ([`Cursor::comments`]).
    pub fn noting(mut self, comments: &[Comment]) -> Self {
        let line = self.origin.line;
        self.comments = comments.iter().filter(|comment| comment.span.start.line > line).cloned().collect(); // unmetered: the comments of one line, each read once
        self
    }

    /// Where the next token starts, or the end of the text.
    pub fn here(&self) -> Pos {
        self.tokens.get(self.index).map_or(self.end, |placed| placed.start)
    }

    /// Span of the next token, or the end-of-line fallback span.
    pub fn here_span(&self) -> Span {
        self.wrong()
    }

    /// Consumes tokens while their start position is strictly before `end`.
    pub fn skip_before(&mut self, end: Pos) {
        while let Some(placed) = self.tokens.get(self.index) {
            if (placed.start.line, placed.start.column) < (end.line, end.column) {
                self.advance();
            } else {
                break;
            }
        }
    }

    /// From `start` to the end of the last token taken.
    pub fn since(&self, start: Pos) -> Span {
        Span::new(start, self.last.max(start))
    }

    /// The text a refusal here is about: the next token, or, at the end
    /// of the text, where something is missing, the last token before it.
    pub fn wrong(&self) -> Span {
        match self.tokens.get(self.index) {
            Some(placed) => Span::new(placed.start, placed.end),
            None => self.last_token(),
        }
    }

    /// The last token of the text: where a refusal of something missing
    /// at the end of a line is. With no token at all (an empty `${}`), the
    /// one character after where the text ends, the `}`.
    pub fn last_token(&self) -> Span {
        match self.tokens.last() {
            Some(placed) => Span::new(placed.start, placed.end),
            None => along(self.end, 1),
        }
    }

    pub fn done(&self) -> bool {
        self.index >= self.tokens.len()
    }

    /// Consumes the next token without inspecting it.
    pub fn skip_one(&mut self) {
        if !self.done() {
            self.advance();
        }
    }

    /// Whether any remaining token on this line is a name matching `pred`.
    pub fn has_name(&self, pred: impl Fn(&str) -> bool) -> bool {
        self.tokens
            .get(self.index..)
            .unwrap_or_default()
            .iter()
            .any(|placed| matches!(&placed.token, Token::Name(name) if pred(name)))
    }

    fn advance(&mut self) {
        if let Some(placed) = self.tokens.get(self.index) {
            self.last = placed.end;
        }
        self.index = self.index.saturating_add(1);
    }

    /// Refuses anything left on the line.
    pub fn finish(&self) -> Read<()> {
        if self.done() { Ok(()) } else { Err(self.expected(SYNTAX_AFTER_END, "the end of the line")) }
    }

    /// Refuses the next token, or the end of the line, as not `what`, with
    /// `kind`; a mark from another language is refused as that
    /// ([`crate::foreign::mark`]).
    pub fn expected(&self, kind: Kind, what: &str) -> Box<Refused> {
        self.expected_mark(kind, what, None)
    }

    /// As [`Cursor::expected`], where the form wanted the mark `wanted`.
    fn expected_mark(&self, kind: Kind, what: &str, wanted: Option<&str>) -> Box<Refused> {
        let in_type = (self.index == self.type_at).then_some(self.type_side);
        crate::foreign::mark(&self.tokens, self.index, wanted, in_type, self.general(kind, what))
    }

    /// The reader's general answer for the next token, or the end of the
    /// line, as not `what`.
    fn general(&self, kind: Kind, what: &str) -> Box<Refused> {
        // `since last_seen`: the word that is called, written without its
        // brackets.
        let before = self.index.checked_sub(1).and_then(|index| self.tokens.get(index)).map(|placed| &placed.token);
        if let (Some(Token::Name(word)), Some(Token::Name(name))) = (before, self.peek(0)) {
            if word == words::SINCE {
                return Refused::since_brackets(kind, self.wrong(), name);
            }
        }
        let found = match self.peek(0) {
            None => "the end of the line".to_string(),
            Some(Token::Name(name)) => format!("`{name}`"),
            Some(Token::Mark(mark)) => format!("`{mark}`"),
            Some(Token::Number(_) | Token::Percent(_)) => "a number".to_string(),
            Some(Token::Rem(_)) => "a length".to_string(),
            Some(Token::Duration(..) | Token::Time(..)) => "a length of time".to_string(),
            Some(Token::TimeOfDay(..) | Token::MisreadTime(_)) => "a time of day".to_string(),
            Some(Token::Text(_) | Token::Template(_)) => "quoted text".to_string(),
            Some(Token::Color(color)) => format!("`{color}`"),
        };
        Refused::new(kind, self.wrong(), format!("expected {what}, found {found}"))
    }

    /// What it is when `mark` is not next: a bracket left open when the
    /// line ends where its closing bracket belongs, else a mark missing
    /// from the form.
    fn missing(&self, mark: &str) -> Kind {
        if self.done() && words::CLOSING.contains(&mark) { SYNTAX_UNCLOSED } else { SYNTAX_EXPECTED }
    }

    fn peek(&self, ahead: usize) -> Option<&Token> {
        self.tokens.get(self.index.saturating_add(ahead)).map(|placed| &placed.token)
    }

    pub fn is_mark(&self, mark: &str) -> bool {
        self.mark_at(0, mark)
    }

    fn mark_at(&self, ahead: usize, mark: &str) -> bool {
        matches!(self.peek(ahead), Some(Token::Mark(found)) if *found == mark)
    }

    /// Whether the mark `mark` is the token `ahead` tokens on.
    pub fn mark_ahead(&self, ahead: usize, mark: &str) -> bool {
        self.mark_at(ahead, mark)
    }

    /// Whether a top-level `=` appears from `ahead` tokens onward (after the
    /// type of `resource name: Type = call(...)`) rather than belonging to a
    /// `retry=` clause on a handed-in resource (`resource name: Type retry=...`).
    pub fn asked_equals_after_type(&self, ahead: usize) -> bool {
        let from = self.index.saturating_add(ahead);
        let Some(rest) = self.tokens.get(from..) else {
            return false;
        };
        let mut depth: usize = 0;
        for (offset, placed) in rest.iter().enumerate() {
            match &placed.token {
                Token::Mark(mark) if *mark == words::OPEN || *mark == words::OPEN_LIST || *mark == words::ENUM_OPEN => {
                    depth = depth.saturating_add(1);
                }
                Token::Mark(mark) if *mark == words::CLOSE || *mark == words::CLOSE_LIST || *mark == words::ENUM_CLOSE => {
                    depth = depth.saturating_sub(1);
                }
                Token::Mark(mark) if depth == 0 && *mark == words::EQUALS => {
                    let preceded_by_retry_clause = offset > 1
                        && matches!(
                            rest.get(offset.saturating_sub(1)).map(|t| &t.token),
                            Some(Token::Name(name)) if name == words::RETRY
                        )
                        && !matches!(
                            rest.get(offset.saturating_sub(2)).map(|t| &t.token),
                            Some(Token::Mark(m)) if *m == words::DOT
                        );
                    return !preceded_by_retry_clause;
                }
                _ => {}
            }
        }
        false
    }

    /// Whether the `match` next takes its cases in braces: a `{` follows
    /// the whole value it matches. Read past the brackets in that value,
    /// and past each `match` in it with the braces of its own cases, as
    /// `match (match picked { … })` with cases beneath matches a value
    /// that holds one.
    pub fn braced_match(&self) -> bool {
        // How many `match`es are read whose `{` is still to come, the one
        // next among them; how deep in brackets; and how deep in the
        // braces of a `match` inside the value.
        let (mut waiting, mut brackets, mut braces) = (1usize, 0usize, 0usize);
        // Whether the token before is `.` or `?.`, after which `match` is
        // a field's name.
        let mut field = false;
        // unmetered: the line's tokens after `match`, each looked at once
        for placed in self.tokens.get(self.index.saturating_add(1)..).unwrap_or_default() {
            let after_dot = std::mem::replace(&mut field, matches!(&placed.token, Token::Mark(mark) if *mark == words::DOT || *mark == words::OPTIONAL_DOT));
            match &placed.token {
                Token::Mark(mark) if braces > 0 => {
                    if *mark == words::BRACE_OPEN {
                        braces = braces.saturating_add(1);
                    } else if *mark == words::BRACE_CLOSE {
                        braces = braces.saturating_sub(1);
                    }
                }
                _ if braces > 0 => {}
                Token::Name(name) if brackets == 0 && !after_dot && name == words::MATCH => waiting = waiting.saturating_add(1),
                Token::Mark(mark) if *mark == words::OPEN || *mark == words::OPEN_LIST => brackets = brackets.saturating_add(1),
                Token::Mark(mark) if words::CLOSING.contains(mark) => match brackets.checked_sub(1) {
                    Some(inside) => brackets = inside,
                    None => return false,
                },
                Token::Mark(mark) if brackets == 0 && *mark == words::BRACE_OPEN => {
                    if waiting == 1 {
                        return true;
                    }
                    waiting = waiting.saturating_sub(1);
                    braces = 1;
                }
                _ => {}
            }
        }
        false
    }

    /// Whether a name and then `=` come next: `failed = false`, `id="close"`.
    pub fn at_assignment(&self) -> bool {
        matches!(self.peek(0), Some(Token::Name(_))) && self.mark_at(1, words::EQUALS)
    }

    pub fn eat(&mut self, mark: &str) -> bool {
        let found = self.is_mark(mark);
        if found {
            self.advance();
        }
        found
    }

    pub fn expect(&mut self, mark: &str) -> Read<()> {
        if self.eat(mark) { Ok(()) } else { Err(self.expected_mark(self.missing(mark), &format!("`{mark}`"), Some(mark))) }
    }

    pub fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(0), Some(Token::Name(found)) if found == word)
    }

    pub fn is_word_at(&self, offset: usize, word: &str) -> bool {
        matches!(self.peek(offset), Some(Token::Name(found)) if found == word)
    }

    /// Whether the text holds the name `word` exactly at `at`, taken or
    /// not.
    pub fn word_at(&self, word: &str, at: Span) -> bool {
        self.tokens.iter().any(|placed| matches!(&placed.token, Token::Name(found) if found == word) && Span::new(placed.start, placed.end) == at)
    }

    pub fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        if found {
            self.advance();
        }
        found
    }

    pub fn expect_word(&mut self, word: &str) -> Read<()> {
        if self.eat_word(word) { Ok(()) } else { Err(self.expected(SYNTAX_EXPECTED, &format!("`{word}`"))) }
    }

    /// Whether a token follows the current one.
    pub fn has_second(&self) -> bool {
        self.peek(1).is_some()
    }

    /// Whether a third token exists on this cursor (index + 2).
    pub fn has_third(&self) -> bool {
        self.peek(2).is_some()
    }

    /// Whether the cursor stands at `case <pattern> = <value>` right after `if`
    /// (distinguished from a boolean variable named `case` in `if case`, `if case and ...`,
    /// `if case == ...`, `if case is ...`, or `if case then ...`).
    pub fn at_if_case(&self) -> bool {
        if !self.is_word(words::CASE) {
            return false;
        }
        matches!(
            self.peek(1),
            Some(Token::Name(next))
                if !matches!(next.as_str(), words::AND | words::OR | words::IS | words::THEN)
        )
    }

    /// Parses `case <pattern> = <value>` after `if` / `else if` / `keep if`.
    pub fn if_case_head(&mut self) -> Read<IfCaseHead> {
        self.expect_word(words::CASE)?;
        let pattern_start = self.here();
        let pattern = self.case_pattern()?;
        let pattern_at = self.since(pattern_start);
        self.expect(words::EQUALS)?;
        let value = self.expression()?;
        Ok(IfCaseHead { pattern_at, pattern, value })
    }

    /// Parses `<Variant>` or `<Enum>.<Variant>` after `is`, refusing trailing `(...)`.
    pub fn is_variant_target(&mut self) -> Read<(Option<Name>, Name)> {
        let first = self.name("a case's name")?;
        let (qualifier, variant) = if self.eat(words::DOT) {
            let variant = self.name("a case's name")?;
            (Some(first), variant)
        } else {
            (None, first)
        };
        if self.is_mark(words::OPEN) {
            let at = self.wrong();
            return Err(Refused::new(
                SYNTAX_EXPECTED,
                at,
                format!(
                    "`{}` checks only the case tag and does not bind payload values; use `{} {} {}(…) = …` to bind payload values, or remove `(…)`",
                    words::IS,
                    words::IF,
                    words::CASE,
                    variant.text,
                ),
            ));
        }
        Ok((qualifier, variant))
    }

    /// Whether the token after the next one is a name: `purchase completed`.
    pub fn name_follows(&self) -> bool {
        matches!(self.peek(1), Some(Token::Name(_)))
    }

    /// Whether the token after this one starts a case's pattern
    /// ([`Self::pattern`]): a name, quoted text, a number, or `-` and a
    /// number.
    pub fn pattern_follows(&self) -> bool {
        match self.peek(1) {
            Some(Token::Name(_) | Token::Text(_) | Token::Number(_)) => true,
            Some(Token::Mark(mark)) if *mark == words::MINUS => matches!(self.peek(2), Some(Token::Number(_))),
            _ => false,
        }
    }

    /// Whether the next token is quoted text.
    pub fn at_text(&self) -> bool {
        matches!(self.peek(0), Some(Token::Text(_)))
    }

    /// The keyword a line starts with, when it starts with a name.
    pub fn first_name(&self) -> Option<&str> {
        match self.peek(0) {
            Some(Token::Name(name)) => Some(name),
            _ => None,
        }
    }

    pub fn name(&mut self, what: &str) -> Read<Name> {
        let start = self.here();
        let Some(Token::Name(text)) = self.peek(0) else { return Err(self.expected(SYNTAX_EXPECTED, what)) };
        let text = text.clone();
        self.advance();
        Ok(Name { text, span: self.since(start) })
    }

    pub fn text(&mut self, what: &str) -> Read<Text> {
        let start = self.here();
        let Some(Token::Text(text)) = self.peek(0) else { return Err(self.expected(SYNTAX_EXPECTED, what)) };
        let text = text.clone();
        self.advance();
        Ok(Text { text, span: self.since(start) })
    }

    /// Quoted text that names something a step of a test looks up, held to
    /// the bound on a name ([`crate::tokens::named`]).
    pub fn quoted_name(&mut self, what: &str) -> Read<Text> {
        let text = self.text(what)?;
        crate::tokens::named(text.span, &text.text)?;
        Ok(text)
    }

    /// A number written out, `23` or `1.5`, and where it is written; the
    /// next token refused with `kind` as not `what` when it is none.
    pub fn number(&mut self, kind: Kind, what: &str) -> Read<(f64, Span)> {
        let start = self.here();
        let Some(Token::Number(value)) = self.peek(0) else { return Err(self.expected(kind, what)) };
        let value = *value;
        self.advance();
        Ok((value, self.since(start)))
    }

    /// Whether the next token(s) form a number, optionally preceded by `-`.
    pub fn at_signed_number(&self) -> bool {
        self.signed_number_len(0).is_some()
    }

    fn signed_number_len(&self, offset: usize) -> Option<usize> {
        if matches!(self.peek(offset), Some(Token::Number(_))) {
            Some(1)
        } else if self.mark_at(offset, words::MINUS) && matches!(self.peek(offset.saturating_add(1)), Some(Token::Number(_))) {
            Some(2)
        } else {
            None
        }
    }

    /// A signed number written out, `120` or `-240` or `0.5`, and where
    /// it is written.
    pub fn signed_number(&mut self, kind: Kind, what: &str) -> Read<(f64, Span)> {
        let start = self.here();
        let negative = self.eat(words::MINUS);
        let Some(Token::Number(value)) = self.peek(0) else { return Err(self.expected(kind, what)) };
        let value = if negative { -*value } else { *value };
        self.advance();
        Ok((value, self.since(start)))
    }

    /// Whether the next tokens begin a `key=` row selector on a test step
    /// (distinct from `key "Enter"` in `type`).
    pub fn at_key_clause(&self) -> bool {
        self.at_assignment() && self.first_name() == Some(words::KEY)
    }

    /// Parses one literal row key (`"pro"`, `1`, `-2`, `true`, `false`, `500ms`, `-2s`, `1.5s`).
    pub fn plain_key(&mut self) -> Read<crate::syntax::PlainKey> {
        let what = "a row key literal (quoted text, number, boolean, or duration)";
        let start = self.here();
        if self.at_text() {
            let text = self.text(what)?;
            return Ok(crate::syntax::PlainKey {
                span: text.span,
                kind: crate::syntax::PlainKeyKind::Text(text.text),
            });
        }
        if self.eat_word(words::TRUE) {
            return Ok(crate::syntax::PlainKey {
                span: self.since(start),
                kind: crate::syntax::PlainKeyKind::Bool(true),
            });
        }
        if self.eat_word(words::FALSE) {
            return Ok(crate::syntax::PlainKey {
                span: self.since(start),
                kind: crate::syntax::PlainKeyKind::Bool(false),
            });
        }
        if self.at_signed_number() {
            let (n, span) = self.signed_number(SYNTAX_EXPECTED, what)?;
            return Ok(crate::syntax::PlainKey {
                span,
                kind: crate::syntax::PlainKeyKind::Number(n),
            });
        }
        if matches!(self.peek(0), Some(Token::Duration(..) | Token::Time(..))) {
            let duration = self.take_time(what)?;
            return Ok(crate::syntax::PlainKey {
                span: duration.span,
                kind: crate::syntax::PlainKeyKind::Duration { duration, negative: false },
            });
        }
        if self.mark_at(0, words::MINUS)
            && matches!(self.peek(1), Some(Token::Duration(..) | Token::Time(..)))
        {
            self.advance();
            let duration = self.take_time(what)?;
            return Ok(crate::syntax::PlainKey {
                span: self.since(start),
                kind: crate::syntax::PlainKeyKind::Duration { duration, negative: true },
            });
        }
        Err(self.expected(SYNTAX_EXPECTED, what))
    }

    /// Whether the next tokens begin a pacing clause (`hold=`,
    /// `duration=`, `at=`, or `from=`).
    pub fn at_pacing_word(&self) -> bool {
        self.at_assignment() && self.first_name().is_some_and(|name| words::PACING_WORDS.contains(&name))
    }

    /// Whether the next tokens are `from=<x> <y>` (two signed numbers),
    /// which cannot be a single `name=value` attribute.
    pub fn at_from_pacing(&self) -> bool {
        if !self.at_assignment() || self.first_name() != Some(words::FROM) {
            return false;
        }
        let Some(first_len) = self.signed_number_len(2) else { return false };
        self.signed_number_len(2usize.saturating_add(first_len)).is_some()
    }

    /// Whether the next tokens are a syntactically complete pacing
    /// clause (`from=<x> <y>`, or `hold=`/`duration=`/`at=` with a
    /// duration literal).
    pub fn at_pacing_clause(&self) -> bool {
        if self.at_from_pacing() {
            return true;
        }
        self.at_assignment()
            && self.first_name().is_some_and(|name| name == words::HOLD || name == words::DURATION || name == words::AT)
            && matches!(self.peek(2), Some(Token::Duration(_, _) | Token::Time(_, _)))
    }

    /// A length of time on a take's clock: a whole one (`2s`, `600ms`) or
    /// a decimal one (`1.2s`), the tokens every time is read as, the
    /// decimal one held as whole milliseconds ([`Duration::of_time`]).
    pub fn take_time(&mut self, what: &str) -> Read<Duration> {
        let start = self.here();
        match self.peek(0) {
            Some(Token::Duration(..)) => self.duration(what),
            Some(Token::Time(value, unit)) => {
                let (value, unit) = (*value, *unit);
                self.advance();
                let span = self.since(start);
                Duration::of_time(span, value, unit).ok_or_else(|| {
                    Refused::new(SYNTAX_EXPECTED, span, format!("a take's time counts whole milliseconds, and this one is finer: write {what}"))
                })
            }
            _ => Err(self.expected(SYNTAX_EXPECTED, what)),
        }
    }

    /// A length of time: `14d`.
    pub fn duration(&mut self, what: &str) -> Read<Duration> {
        let start = self.here();
        let Some(Token::Duration(count, unit)) = self.peek(0) else { return Err(self.expected(SYNTAX_EXPECTED, what)) };
        let (count, unit) = (*count, *unit);
        self.advance();
        Ok(Duration { span: self.since(start), count, unit })
    }

    /// The duration or decimal time after `within` on a `goal` line: `14d`,
    /// `30m`, or a decimal time such as `1.5s` (kept so the checker can refuse
    /// sub-minute limits with `goal.minute`).
    pub fn goal_limit(&mut self, what: &str) -> Read<(Span, crate::syntax::GoalLimitKind)> {
        let start = self.here();
        match self.peek(0) {
            Some(Token::Duration(..)) => {
                let d = self.duration(what)?;
                Ok((d.span, crate::syntax::GoalLimitKind::Duration(d)))
            }
            Some(Token::Time(value, unit)) => {
                let (value, unit) = (*value, *unit);
                self.advance();
                Ok((self.since(start), crate::syntax::GoalLimitKind::Time { value, unit }))
            }
            _ => Err(self.expected(SYNTAX_EXPECTED, what)),
        }
    }

    /// What follows `then` on an `if` line that writes its branches after
    /// it, read with the cursor at `then`, not taken: the text `then`
    /// covers, and, when each is written, what follows it up to the `else`
    /// that ends it and what follows that `else`, each from its first token
    /// to its last. An `else` inside brackets is the branch's own. The
    /// branches are `None` when one is empty, a `then` or `else` is left
    /// over, or `if` stands anywhere after `then`, inside brackets too: a
    /// branch with an `if` of its own is not told apart. Looks at each
    /// token of the line once.
    pub(crate) fn branches(&self) -> (Span, Option<(Span, Option<Span>)>) {
        let then = self.wrong();
        let rest = self.tokens.get(self.index.saturating_add(1)..).unwrap_or_default();
        let mut depth = 0usize;
        let mut split: Option<usize> = None;
        let mut left_over = false;
        for (at, placed) in rest.iter().enumerate() {
            match &placed.token {
                Token::Mark(mark) if *mark == words::OPEN || *mark == words::OPEN_LIST => depth = depth.saturating_add(1),
                Token::Mark(mark) if words::CLOSING.contains(mark) => depth = depth.saturating_sub(1),
                Token::Name(name) if name == words::IF => left_over = true,
                Token::Name(name) if depth == 0 && name == words::THEN => left_over = true,
                Token::Name(name) if depth == 0 && name == words::ELSE => {
                    if split.is_none() {
                        split = Some(at);
                    } else {
                        left_over = true;
                    }
                }
                _ => {}
            }
        }
        let covered = |tokens: &[Placed]| match (tokens.first(), tokens.last()) {
            (Some(first), Some(last)) => Some(Span::new(first.start, last.end)),
            _ => None,
        };
        let branches = match split {
            _ if left_over => None,
            None => covered(rest).map(|yes| (yes, None)),
            Some(at) => {
                let yes = covered(rest.get(..at).unwrap_or_default());
                let no = covered(rest.get(at.saturating_add(1)..).unwrap_or_default());
                yes.zip(no).map(|(yes, no)| (yes, Some(no)))
            }
        };
        (then, branches)
    }

    /// A time of day: `18:00`.
    pub fn time_of_day(&mut self, what: &str) -> Read<TimeOfDay> {
        let start = self.here();
        let Some(Token::TimeOfDay(hour, minute)) = self.peek(0) else { return Err(self.expected(SYNTAX_EXPECTED, what)) };
        let (hour, minute) = (*hour, *minute);
        self.advance();
        Ok(TimeOfDay { span: self.since(start), hour, minute })
    }

    /// `client` or `server`.
    pub fn side(&mut self) -> Read<SideAt> {
        let start = self.here();
        for (word, side) in words::SIDES {
            if self.eat_word(word) {
                return Ok(SideAt { side: *side, span: self.since(start) });
            }
        }
        let sides: Vec<&str> = words::SIDES.iter().map(|(word, _)| *word).collect();
        Err(self.expected(SYNTAX_EXPECTED, &words::either(&sides)))
    }

    /// `client`, `server`, or `web` on an `event` declaration.
    pub fn event_side(&mut self) -> Read<SideAt> {
        let start = self.here();
        for (word, side) in words::EVENT_SIDES {
            if self.eat_word(word) {
                return Ok(SideAt { side: *side, span: self.since(start) });
            }
        }
        let sides: Vec<&str> = words::EVENT_SIDES.iter().map(|(word, _)| *word).collect();
        Err(self.expected(SYNTAX_EXPECTED, &words::either(&sides)))
    }

    /// Whether the next tokens are `name=` or `-name=` (with no space
    /// between `-` and `name`, for vendor-prefixed attributes such as
    /// `-primer-drag-timeline=...`).
    pub fn at_attribute(&self) -> bool {
        self.at_assignment() || self.at_prefixed_attribute()
    }

    fn at_prefixed_attribute(&self) -> bool {
        self.mark_at(0, words::MINUS)
            && matches!(self.peek(1), Some(Token::Name(_)))
            && self.tokens.get(self.index.saturating_add(1)).is_some_and(|placed| !placed.spaced)
            && self.mark_at(2, words::EQUALS)
    }

    /// Whether `mark` follows with no space before it: a call or an index.
    fn tight(&self, mark: &str) -> bool {
        self.is_mark(mark) && self.tokens.get(self.index).is_some_and(|placed| !placed.spaced)
    }

    /// Whether a bracket follows with no space before it: a call.
    pub fn at_call(&self) -> bool {
        self.tight(words::OPEN)
    }

    /// `name=value` pairs to the end of the line.
    pub fn attributes(&mut self) -> Read<Vec<Attribute>> {
        let mut attributes = Vec::new();
        while !self.done() {
            if !self.at_attribute() {
                return Err(self.expected(SYNTAX_EXPECTED, &format!("an attribute, as `name{}value`", words::EQUALS)));
            }
            attributes.push(self.attribute()?);
        }
        Ok(attributes)
    }

    /// `name=value` pairs on a `tag` header line, stopping before a trailing
    /// `needs` capability clause (while still allowing a `needs=...` attribute).
    pub fn tag_attributes(&mut self) -> Read<Vec<Attribute>> {
        let mut attributes = Vec::new();
        while !self.done() {
            if self.is_word(words::NEEDS) && !self.at_attribute() {
                break;
            }
            if !self.at_attribute() {
                return Err(self.expected(SYNTAX_EXPECTED, &format!("an attribute, as `name{}value`", words::EQUALS)));
            }
            attributes.push(self.attribute()?);
        }
        Ok(attributes)
    }

    /// `name=value` pairs on a test or take step, stopping before
    /// `from=<x> <y>` so trailing pacing clauses can be read after it.
    pub fn step_attributes(&mut self) -> Read<Vec<Attribute>> {
        let mut attributes = Vec::new();
        while !self.done() && !self.at_from_pacing() {
            if !self.at_attribute() {
                return Err(self.expected(SYNTAX_EXPECTED, &format!("an attribute, as `name{}value`", words::EQUALS)));
            }
            attributes.push(self.attribute()?);
        }
        Ok(attributes)
    }

    /// `name=value` pairs on `expect not sent` / `expect not called`,
    /// stopping before any pacing clause (`at=`, `hold=`, `duration=`,
    /// `from=`) so trailing pacing on those steps is read as pacing
    /// rather than refused as unexpected fields.
    pub fn step_attributes_before_pacing(&mut self) -> Read<Vec<Attribute>> {
        let mut attributes = Vec::new();
        while !self.done() && !self.at_pacing_clause() {
            if !self.at_attribute() {
                return Err(self.expected(SYNTAX_EXPECTED, &format!("an attribute, as `name{}value`", words::EQUALS)));
            }
            attributes.push(self.attribute()?);
        }
        Ok(attributes)
    }

    /// `name=value` pairs to the end of the line, as [`Self::attributes`],
    /// where a name may go on into its value's fields, `props.plan=value`:
    /// each pair with its name, and beside it the fields after it.
    pub fn sent_fields(&mut self) -> Read<(Vec<Attribute>, Vec<Vec<Name>>)> {
        let mut attributes = Vec::new();
        let mut paths = Vec::new();
        while !self.done() && !self.at_from_pacing() {
            let mut path = Vec::new();
            if !self.at_attribute() && matches!(self.peek(0), Some(Token::Name(_))) && self.mark_at(1, words::DOT) {
                let start = self.here();
                let name = self.name("a field")?;
                while self.eat(words::DOT) {
                    path.push(self.name("a field within it")?);
                }
                self.expect(words::EQUALS)?;
                let value = self.term()?;
                attributes.push(Attribute { span: self.since(start), name, value });
                paths.push(path);
                continue;
            }
            if !self.at_attribute() {
                return Err(self.expected(SYNTAX_EXPECTED, &format!("an attribute, as `name{}value`", words::EQUALS)));
            }
            attributes.push(self.attribute()?);
            paths.push(path);
        }
        Ok((attributes, paths))
    }

    /// One `name=value` or `-name=value` pair, read with the cursor at its name.
    pub fn attribute(&mut self) -> Read<Attribute> {
        let start = self.here();
        let name = if self.at_prefixed_attribute() {
            self.advance();
            let rest = self.name("an attribute")?;
            Name { span: self.since(start), text: format!("{}{}", words::MINUS, rest.text) }
        } else {
            self.name("an attribute")?
        };
        self.expect(words::EQUALS)?;
        let value = self.term()?;
        Ok(Attribute { span: self.since(start), name, value })
    }

    /// What follows a shape's field's type, to the end of the line: marks
    /// (`required`) and `name=value` pairs (`min=1`), each read as an
    /// element's attribute is, in any order. Anything else left on the
    /// line is refused as after its end.
    pub fn rules(&mut self) -> Read<Vec<Rule>> {
        let mut rules = Vec::new();
        while !self.done() {
            if self.at_attribute() {
                let Attribute { span, name, value } = self.attribute()?;
                rules.push(Rule { span, name, value: Some(value) });
            } else if self.first_name().is_some() {
                let name = self.name("a rule")?;
                rules.push(Rule { span: name.span, name, value: None });
            } else {
                self.finish()?;
            }
        }
        Ok(rules)
    }

    /// Inside brackets: whether another item follows, past its comma.
    pub(crate) fn another(&mut self, close: &str, first: bool) -> Read<bool> {
        if self.eat(close) {
            return Ok(false);
        }
        if !first && !self.eat(words::COMMA) {
            return Err(self.expected(self.missing(close), &words::either(&[words::COMMA, close])));
        }
        Ok(true)
    }

    /// `name: type`.
    pub fn field(&mut self) -> Read<Field> {
        let start = self.here();
        let name = self.name("a name")?;
        self.expect(words::COLON)?;
        let is = self.a_type()?;
        Ok(Field { span: self.since(start), name, is, default: None, rules: Vec::new(), comments: Vec::new() })
    }

    /// `(name: type, ...)` of an action: the fields, and apart from them
    /// each name written with no type after it, `pick(n)` or `pick(n?)`, for
    /// the checker to refuse.
    pub fn receives(&mut self) -> Read<(Vec<Field>, Vec<Parameter>)> {
        let mut fields = Vec::new();
        let mut untyped = Vec::new();
        self.expect(words::OPEN)?;
        while self.another(words::CLOSE, fields.is_empty() && untyped.is_empty())? {
            let start = self.here();
            let name = self.name("a name")?;
            let optional = self.eat(words::OPTIONAL);
            if optional || self.is_mark(words::COMMA) || self.is_mark(words::CLOSE) {
                untyped.push(Parameter { span: self.since(start), name, is: None, optional });
                continue;
            }
            self.expect(words::COLON)?;
            let is = self.a_type()?;
            fields.push(Field { span: self.since(start), name, is, default: None, rules: Vec::new(), comments: Vec::new() });
        }
        Ok((fields, untyped))
    }

    /// `(name: type, ...)`: a declaration's parameters. Any may leave out
    /// its type, `props` or `props?`, for the checker to judge where that
    /// is allowed. `line` is the text of the line it is on, and where that
    /// line starts: a parameter written `…name` is refused with the line
    /// rewritten (`parameter.rest`).
    pub fn parameters(&mut self, line: (&str, Pos)) -> Read<Vec<Parameter>> {
        let mut parameters: Vec<Parameter> = Vec::new();
        self.expect(words::OPEN)?;
        while self.another(words::CLOSE, parameters.is_empty())? {
            let start = self.here();
            if self.eat(words::REST) {
                let name = self.name("a parameter's name")?;
                if self.eat(words::COLON) {
                    self.a_type()?;
                }
                let at = self.since(start);
                return Err(Refused::new(PARAMETER_REST, at, rest_message(line, at, &name.text)));
            }
            let name = self.name("a parameter's name")?;
            let mut optional = false;
            let is = if self.eat(words::OPTIONAL) {
                optional = true;
                None
            } else if self.is_mark(words::COMMA) || self.is_mark(words::CLOSE) {
                None
            } else {
                self.expect(words::COLON)?;
                Some(self.a_type()?)
            };
            parameters.push(Parameter { span: self.since(start), name, is, optional });
        }
        Ok(parameters)
    }

    /// Starts reading one level further in, refused past [`MAX_DEPTH`].
    /// Each call is matched by [`Cursor::leave`]. (Not a closure: each
    /// frame on the way down costs stack, and these are on every level.)
    fn enter(&mut self) -> Read<()> {
        if self.depth >= MAX_DEPTH {
            return Err(Refused::too_deep(self.wrong()));
        }
        self.depth = self.depth.saturating_add(1);
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub fn a_type(&mut self) -> Read<Type> {
        Ok(self.tall_type()?.value)
    }

    fn tall_type(&mut self) -> Read<Tall<Type>> {
        self.enter()?;
        let read = self.a_type_within();
        self.leave();
        read
    }

    fn a_type_within(&mut self) -> Read<Tall<Type>> {
        let start = self.here();
        self.type_at = self.index;
        self.type_side = Side::BeforeValue;
        let name = self.name("a type")?;
        let (kind, mut height) = if name.text == words::ACTION {
            if self.at_call() {
                self.expect(words::OPEN)?;
                let receives = self.tall_type()?;
                self.expect(words::CLOSE)?;
                (TypeKind::Action(Some(Box::new(receives.value))), over(self.since(start), &[receives.height])?)
            } else {
                (TypeKind::Action(None), LEAF)
            }
        } else if name.text == words::MAP && self.at_call() {
            self.expect(words::OPEN)?;
            let key = self.tall_type()?;
            self.expect(words::COMMA)?;
            let value = self.tall_type()?;
            self.expect(words::CLOSE)?;
            let height = over(self.since(start), &[key.height, value.height])?;
            (TypeKind::Map { key: Box::new(key.value), value: Box::new(value.value) }, height)
        } else if name.text == words::ENUM && self.is_mark(words::ENUM_OPEN) {
            self.advance();
            (TypeKind::Enum(self.members()?), LEAF)
        } else if name.text == words::ENUM {
            // `enum` alone, with no values.
            return Err(members_unquoted(name.span, None));
        } else if name.text == words::OPTION && self.is_mark(words::ENUM_OPEN) {
            // `option<T>`: a `T` or `none`.
            self.advance();
            let inner = self.tall_type()?;
            if !self.close_enum() {
                return Err(self.expected_mark(SYNTAX_EXPECTED, &format!("`{}`", words::ENUM_CLOSE), Some(words::ENUM_CLOSE)));
            }
            if matches!(inner.value.kind, TypeKind::Optional(_)) {
                return Err(option_nested(inner.value.span));
            }
            (TypeKind::Optional(Box::new(inner.value)), over(self.since(start), &[inner.height])?)
        } else {
            (TypeKind::Named(name.text), LEAF)
        };
        // Whether the type so far is an `option<T>`, which a `?` after it
        // would make an option of an option.
        let mut option_written = matches!(kind, TypeKind::Optional(_));
        let mut is = Type { span: self.since(start), kind };
        loop {
            let at = self.wrong();
            let list = self.is_mark(words::OPEN_LIST) && self.mark_at(1, words::CLOSE_LIST);
            // `T??`, read as one mark: a `?` after a `?`, an option inside
            // an option.
            if !list && self.is_mark(words::OPTIONAL_TWICE) {
                return Err(option_nested(Span { start: is.span.start, end: at.end }));
            }
            if !list && !self.is_mark(words::OPTIONAL) {
                self.type_at = self.index;
                self.type_side = Side::AfterValue;
                return Ok(Tall { value: is, height, parenthesized: false });
            }
            if !list && option_written {
                return Err(option_nested(is.span));
            }
            // `T?` is refused for `option<T>`; an action with `?` after it is
            // read, for the checker to refuse as an action prop that may be
            // `none` (`prop.optional_action`), as it does `option<action>`.
            if !list && !matches!(is.kind, TypeKind::Action(_)) {
                return Err(self.question_mark(&is, at));
            }
            // After `?`, another `?` is an option inside an option.
            option_written = !list;
            height = over(at, &[height])?;
            self.advance();
            let of = Box::new(is);
            let kind = if list {
                self.advance();
                TypeKind::List(of)
            } else {
                TypeKind::Optional(of)
            };
            is = Type { span: self.since(start), kind };
        }
    }

    /// An `enum<…>`'s members, after its `<` and through its `>`: quoted
    /// text, a comma between each two, at least one, each once. An enum
    /// with none, and a member written as a bare name, are refused
    /// (`enum.member_unquoted`), the first bare one with the edit that
    /// quotes it when it is the only one and its text is no other
    /// member's; a member written twice is refused at the second
    /// (`enum.member_twice`).
    fn members(&mut self) -> Read<Vec<Text>> {
        if self.is_mark(words::ENUM_CLOSE) || self.is_mark(words::AT_LEAST) {
            let at = self.wrong();
            return Err(members_unquoted(at, None));
        }
        let mut members: Vec<Text> = Vec::new();
        let mut bare: Vec<Span> = Vec::new();
        loop {
            let at = self.wrong();
            match self.peek(0) {
                Some(Token::Name(name)) => {
                    let text = name.clone();
                    self.advance();
                    bare.push(at);
                    members.push(Text { text, span: at });
                }
                _ => members.push(self.text("a value of the enum, in quotes")?),
            }
            if self.eat(words::COMMA) {
                continue;
            }
            if self.close_enum() {
                break;
            }
            return Err(self.expected_mark(SYNTAX_EXPECTED, &format!("`{}` or `{}`", words::COMMA, words::ENUM_CLOSE), Some(words::ENUM_CLOSE)));
        }
        let twice = {
            let mut seen: crate::hashed::HashSet<&str> = crate::hashed::HashSet::new();
            members.iter().position(|member| !seen.insert(member.text.as_str())) // unmetered: the members of one line, each looked up once
        };
        if let Some(first) = bare.first() {
            return Err(members_unquoted(*first, Some((&members, bare.len() == 1 && twice.is_none()))));
        }
        if let Some(twice) = twice.and_then(|index| members.get(index)) {
            return Err(member_twice(twice));
        }
        Ok(members)
    }

    /// Takes the `>` that closes an `enum<…>`. A `>=` there is its `>` and
    /// then `=`, as in `state plan: enum<"a", "b">= "a"`: the `=` is left
    /// as the next token.
    fn close_enum(&mut self) -> bool {
        if self.eat(words::ENUM_CLOSE) {
            return true;
        }
        let Some(placed) = self.tokens.get_mut(self.index).filter(|placed| matches!(placed.token, Token::Mark(mark) if mark == words::AT_LEAST)) else {
            return false;
        };
        let after = Pos::new(placed.start.line, placed.start.column.saturating_add(1));
        placed.token = Token::Mark(words::EQUALS);
        placed.start = after;
        placed.spaced = false;
        self.last = after;
        true
    }

    pub fn pattern(&mut self) -> Read<Pattern> {
        let plain_name = matches!(self.peek(0), Some(Token::Name(name)) if name != words::NONE && name != words::ELSE);
        // `Enum.Variant` or `Enum.Variant(b1, b2)`.
        if plain_name && self.mark_at(1, words::DOT) {
            let qualifier = self.name("an enum's name")?;
            self.expect(words::DOT)?;
            let name = self.name("a case's name")?;
            let binders = if self.eat(words::OPEN) { Some(self.pattern_binders(&name.text)?) } else { None };
            return Ok(Pattern::Variant { qualifier: Some(Box::new(qualifier)), name, binders });
        }
        // `some(v)` or `Variant(b1, b2)`.
        if plain_name && self.mark_at(1, words::OPEN) {
            let name = self.name("a case's name")?;
            self.advance();
            let mut binders = self.pattern_binders(&name.text)?;
            if name.text == words::SOME && binders.len() == 1 {
                if let Some(named) = binders.pop() {
                    return Ok(Pattern::Some(named));
                }
            }
            return Ok(Pattern::Variant { qualifier: None, name, binders: Some(binders) });
        }
        let pattern = match self.peek(0) {
            Some(Token::Name(name)) if name == words::NONE => Pattern::None,
            Some(Token::Name(name)) if name == words::ELSE => Pattern::Else,
            Some(Token::Name(name)) => Pattern::Name(name.clone()),
            Some(Token::Text(text)) => Pattern::Text(text.clone()),
            Some(Token::Number(number)) => Pattern::Number(*number),
            Some(Token::Mark(mark)) if *mark == words::MINUS => match self.peek(1) {
                Some(Token::Number(number)) => {
                    let number = -*number;
                    self.advance();
                    Pattern::Number(number)
                }
                _ => return Err(self.expected(SYNTAX_EXPECTED, &format!("a number after `{}`", words::MINUS))),
            },
            _ => {
                let what = format!("a case: a name, quoted text, a number, `{}` or `{}`", words::NONE, words::ELSE);
                return Err(self.expected(SYNTAX_EXPECTED, &what));
            }
        };
        self.advance();
        Ok(pattern)
    }

    fn pattern_binders(&mut self, variant_name: &str) -> Read<Vec<Name>> {
        if self.is_mark(words::CLOSE) {
            let at = self.wrong();
            return Err(Refused::new(
                SYNTAX_EXPECTED,
                at,
                format!("a case with no payload bindings is written without `()`: write `{variant_name}` (or `{variant_name}(_)` to ignore a payload)"),
            ));
        }
        let mut binders = Vec::new();
        loop {
            let what = if variant_name == words::SOME { "the name of what the option holds" } else { "a binding name or `_`" };
            binders.push(self.name(what)?);
            if self.eat(words::COMMA) {
                if self.is_mark(words::CLOSE) {
                    break;
                }
                continue;
            }
            break;
        }
        self.expect(words::CLOSE)?;
        Ok(binders)
    }

    /// One or more comma-separated patterns for a `match` arm: `"a"` or
    /// `"a", "b"`.
    pub fn case_pattern(&mut self) -> Read<Pattern> {
        let first_start = self.here();
        let first = self.pattern()?;
        let first_span = self.since(first_start);
        if !self.eat(words::COMMA) {
            return Ok(first);
        }
        let mut items = vec![(first_span, first)];
        loop {
            if self.is_word(words::CASE) {
                return Err(self.expected(SYNTAX_EXPECTED, &format!("`{}`", words::LAMBDA)));
            }
            let item_start = self.here();
            let item = self.pattern()?;
            let item_span = self.since(item_start);
            items.push((item_span, item));
            if !self.eat(words::COMMA) {
                break;
            }
        }
        Ok(Pattern::Or(items))
    }

    pub fn expression(&mut self) -> Read<Expr> {
        Ok(self.tall_expression()?.value)
    }

    pub(crate) fn tall_expression(&mut self) -> Read<Tall<Expr>> {
        self.enter()?;
        let read = self.expression_within();
        self.leave();
        read
    }

    /// The node `kind` from `start` to here, `height` deep.
    fn node(&self, start: Pos, kind: ExprKind, height: usize) -> Tall<Expr> {
        Tall { value: Expr { span: self.since(start), kind }, height, parenthesized: false }
    }

    /// A whole value: `c ? a : b`, or anything tighter. `??` is looser than
    /// `or` and tighter than `? :`, and requires explicit parentheses when
    /// mixed directly with `? :`.
    fn expression_within(&mut self) -> Read<Tall<Expr>> {
        let start = self.here();
        if self.is_word(words::IF) {
            return self.if_value(start);
        }
        let condition = self.binary(0)?;
        if !self.eat(words::OPTIONAL) {
            return Ok(condition);
        }
        // A time of day straight after the `?` may be the two values
        // with the `:` written tight, `on ? 10:20`.
        let timed = self.tokens.get(self.index).filter(|placed| matches!(placed.token, Token::TimeOfDay(..) | Token::MisreadTime(_))).cloned();
        let misread = timed.as_ref().is_some_and(|placed| matches!(placed.token, Token::MisreadTime(_)));
        self.misread_ok = misread;
        let then = self.tall_expression();
        self.misread_ok = false;
        let then = then?;
        if let Some(placed) = timed {
            let at = Span::new(placed.start, placed.end);
            if then.value.span == at && !self.is_mark(words::COLON) {
                return Err(self.colon_spaces(start, &placed));
            }
            if misread {
                return Err(time_of_day_form(at));
            }
        }
        self.expect(words::COLON)?;
        let otherwise = self.tall_expression()?;
        let unparenthesized_coalesce = |expr: &Tall<Expr>| {
            !expr.parenthesized && matches!(expr.value.kind, ExprKind::Binary { operator: Operator::Otherwise, .. })
        };
        if unparenthesized_coalesce(&condition) || unparenthesized_coalesce(&then) || unparenthesized_coalesce(&otherwise) {
            let at = if unparenthesized_coalesce(&condition) {
                condition.value.span
            } else if unparenthesized_coalesce(&then) {
                then.value.span
            } else {
                otherwise.value.span
            };
            return Err(Refused::new(
                SYNTAX_EXPECTED,
                at,
                "parenthesize `??` when mixing it with `? :`, as `(a ?? b) ? c : d` or `c ? a : (b ?? d)`",
            ));
        }
        let height = over(self.since(start), &[condition.height, then.height, otherwise.height])?;
        let kind = ExprKind::If { condition: Box::new(condition.value), then: Box::new(then.value), otherwise: Box::new(otherwise.value) };
        Ok(self.node(start, kind, height))
    }

    /// The refusal of a choice from `start` whose value after its `?` is
    /// `placed`, a time of day, with no `:` after it: the `:` written
    /// with no space before it (`choice.colon_spaces`). Its edit writes a
    /// space on each side of that `:`, and its fix the choice so written
    /// when it is on one line.
    fn colon_spaces(&self, start: Pos, placed: &Placed) -> Box<Refused> {
        let at = Span::new(placed.start, placed.end);
        let written = match &placed.token {
            Token::TimeOfDay(hour, minute) => format!("{hour:02}{}{minute:02}", words::CLOCK_MARK),
            Token::MisreadTime(text) => text.clone(),
            _ => String::new(),
        };
        let (before, after) = written.split_once(words::CLOCK_MARK).unwrap_or((written.as_str(), ""));
        let spaced = format!("{before} {} {after}", words::COLON);
        let choice = self.bytes_at(&[start, placed.start]).and_then(|offsets| {
            let (from, to) = (*offsets.first()?, *offsets.get(1)?);
            Some(format!("{}{spaced}", self.source.get(from..to)?))
        });
        let fix = match choice {
            Some(choice) if !choice.contains('\n') => format!("Write `{choice}`."),
            _ => format!("Write `{spaced}`, with a space on each side of the `{}`.", words::COLON),
        };
        let message = format!("`{written}` reads as a time of day, and a choice's `{}` takes a space on each side", words::COLON);
        Box::new(Refused { id: CHOICE_COLON_SPACES.id, at, message, fix: Remedy::written(Written::ChoiceColonSpaces, fix), write: Some(Edit { at, text: spaced }) })
    }

    /// A value written `if c then a else b`, read with the cursor at `if`,
    /// refused as `value.if_then` over the outermost one's `then`. It is
    /// read whole first, each one inside it too, so the refusal's edit
    /// writes all of them with `?` and `:` at once, a condition that is
    /// itself a choice in brackets; the edit is the line's own text with
    /// only those words changed. One inside another is read, not refused,
    /// and gives its choice to the one around it.
    fn if_value(&mut self, start: Pos) -> Read<Tall<Expr>> {
        let outermost = self.within_if == 0;
        if outermost {
            self.chosen.clear();
        }
        self.within_if = self.within_if.saturating_add(1);
        let read = self.if_value_within(start);
        self.within_if = self.within_if.saturating_sub(1);
        let (value, then) = read?;
        if !outermost {
            return Ok(value);
        }
        let at = Span::new(start, self.since(start).end);
        let rewritten = self.rewritten(at);
        let fix = match rewritten.as_deref() {
            Some(text) if !text.contains('\n') => Remedy::written(Written::IfThenValue, format!("Write `{text}`.")),
            _ => VALUE_IF_THEN.remedy(),
        };
        let write = rewritten.map(|text| Edit { at, text });
        let message = format!("a choice between two values is written `c {} a {} b`", words::OPTIONAL, words::COLON);
        Err(Box::new(Refused { id: VALUE_IF_THEN.id, at: then, message, fix, write }))
    }

    /// [`Self::if_value`]'s reading: the value, and where its `then` is.
    fn if_value_within(&mut self, start: Pos) -> Read<(Tall<Expr>, Span)> {
        self.expect_word(words::IF)?;
        let leading = Span::new(start, self.here());
        let condition = self.tall_expression()?;
        let then = self.wrong();
        self.expect_word(words::THEN)?;
        let yes = self.tall_expression()?;
        let otherwise = self.wrong();
        self.expect_word(words::ELSE)?;
        let no = self.tall_expression()?;
        let chosen_condition = matches!(condition.value.kind, ExprKind::If { .. }).then_some(Span::new(leading.end, condition.value.span.end));
        self.chosen.push(IfWords { leading, then, otherwise, chosen_condition });
        let height = over(self.since(start), &[condition.height, yes.height, no.height])?;
        let kind = ExprKind::If { condition: Box::new(condition.value), then: Box::new(yes.value), otherwise: Box::new(no.value) };
        Ok((self.node(start, kind, height), then))
    }

    /// A `match` written as a value, read with the cursor at `match`:
    /// `match picked { case some(p) => p, case none => 0 }`. Its cases
    /// are in braces, each `case`, its pattern, `=>` and its value, a comma
    /// between each two and one after the last allowed. Which cases it
    /// takes is the checker's to say, as for a `match` with its cases on
    /// the lines beneath it.
    fn brace_match(&mut self, start: Pos) -> Read<Tall<Expr>> {
        self.expect_word(words::MATCH)?;
        let subject = self.tall_expression()?;
        self.expect(words::BRACE_OPEN)?;
        let mut heights = vec![subject.height];
        let mut cases = Vec::new();
        let mut written = Vec::new();
        loop {
            if !cases.is_empty() && !self.is_mark(words::BRACE_CLOSE) {
                self.expect(words::COMMA)?;
            }
            if self.eat(words::BRACE_CLOSE) {
                break;
            }
            let case_start = self.here();
            self.expect_word(words::CASE)?;
            let from = self.here();
            let pattern = self.case_pattern()?;
            let at = self.since(from);
            self.expect(words::LAMBDA)?;
            let head = self.since(case_start);
            let value = self.tall_expression()?;
            heights.push(value.height);
            written.push(CaseWritten { at, pattern: String::new(), word: true, mark: CaseMark::Lambda, head, value: None, lines: None, simple: false, above: Vec::new() });
            cases.push(Case { span: self.since(case_start), pattern, value: value.value, comments: Vec::new() });
        }
        let span = self.since(start);
        let height = over(span, &heights)?;
        // The value matched and each case's pattern as written, each
        // place found by one look ([`Cursor::bytes_at`]).
        let mut places = vec![subject.value.span.start, subject.value.span.end];
        for case in &written { // unmetered: one for each case read above
            places.push(case.at.start);
            places.push(case.at.end);
        }
        let offsets = self.bytes_at(&places).unwrap_or_default();
        let text = |from: usize| Some(self.source.get(*offsets.get(from)?..*offsets.get(from.saturating_add(1))?)?.to_string());
        for (index, case) in written.iter_mut().enumerate() { // unmetered: one for each case read above
            case.pattern = text(index.saturating_mul(2).saturating_add(2)).unwrap_or_default();
        }
        // No edit writes this `match` again as a choice by comparison, so
        // the rest of what [`Chooser`] keeps for one is left empty.
        let chooser = Chooser { at: span, subject: text(0).filter(|text| !text.contains('\n')).unwrap_or_default(), cases: written, ..Chooser::default() };
        let kind = ExprKind::Match { value: Box::new(subject.value), cases, chooser: Box::new(chooser) };
        Ok(self.node(start, kind, height))
    }

    /// The text `at` covers, with the words of each value written with
    /// `if` read inside it ([`Cursor::chosen`]) changed: `if` and what
    /// follows it up to the condition left out, `then` written `?` and
    /// `else` written `:`, and a condition that is a choice put in
    /// brackets. Each comment among the lines it covers is written back
    /// on its own line, as the author wrote it, so the brackets carry on
    /// over it as they did. `None` when a place is not in the text, or
    /// when a change would take out a comment, so no edit is offered.
    fn rewritten(&self, at: Span) -> Option<String> {
        let mut changes: Vec<(Span, String)> = Vec::new();
        for words in &self.chosen { // unmetered: four changes for each value read, which the reader read once
            changes.push((words.leading, String::new()));
            if let Some(condition) = words.chosen_condition {
                changes.push((Span::new(condition.start, condition.start), "(".to_string()));
                changes.push((Span::new(condition.end, condition.end), ")".to_string()));
            }
            changes.push((words.then, words::OPTIONAL.to_string()));
            changes.push((words.otherwise, words::COLON.to_string()));
        }
        for comment in self.comments.iter().filter(|comment| at.start < comment.span.start && comment.span.start < at.end) { // unmetered: the comments of one line, each read once
            let line = Pos::new(comment.span.start.line, 1);
            let margin = " ".repeat(usize::try_from(comment.span.start.column.saturating_sub(1)).unwrap_or(0)); // unmetered: a comment's indent, within the line's text
            changes.push((Span::new(line, line), format!("{margin}{}{}", words::COMMENT, comment.text)));
        }
        changes.sort_by_key(|(span, text)| (span.start, span.end, text.is_empty())); // unmetered: sorts the changes above, once
        // Every place the edit needs, each found by one look.
        let mut places: Vec<Pos> = Vec::with_capacity(changes.len().saturating_mul(2).saturating_add(2)); // unmetered: two places for each change above
        places.push(at.start);
        places.push(at.end);
        for (span, _) in &changes { // unmetered: the changes above, each once
            places.push(span.start);
            places.push(span.end);
        }
        let offsets = self.bytes_at(&places)?;
        let (from, to) = (*offsets.first()?, *offsets.get(1)?);
        let mut text = String::new();
        let mut copied = from;
        for (index, (_, put)) in changes.iter().enumerate() { // unmetered: the changes above, each once
            let start = *offsets.get(index.saturating_mul(2).saturating_add(2))?;
            let end = *offsets.get(index.saturating_mul(2).saturating_add(3))?;
            text.push_str(self.source.get(copied..start)?);
            text.push_str(put);
            copied = end.max(copied);
        }
        text.push_str(self.source.get(copied..to)?);
        Some(text)
    }

    /// `option.question_mark` at a type `of` and the `?` after it, `mark`:
    /// the edit writes `option<…>` around the type as written, when it is
    /// on one line.
    fn question_mark(&self, of: &Type, mark: Span) -> Box<Refused> {
        use crate::refusals::OPTION_QUESTION_MARK;
        let at = Span { start: of.span.start, end: mark.end };
        let inner = self.written(of.span).filter(|text| !text.contains('\n'));
        let message = match inner {
            Some(inner) => format!("`{inner}?` is no type: {} `{inner}` that may be missing is `{}<{inner}>`", crate::check::article(&inner), words::OPTION),
            None => format!("a `?` after a type is not read: a value that may be missing is `{}<…>`", words::OPTION),
        };
        let fix = match inner {
            Some(inner) => Remedy::written(Written::QuestionMark, format!("Write `{}<{inner}>` in place of `{inner}?`.", words::OPTION)),
            None => OPTION_QUESTION_MARK.remedy(),
        };
        let write = inner.map(|inner| Edit { at, text: format!("{}<{inner}>", words::OPTION) });
        Box::new(Refused { id: OPTION_QUESTION_MARK.id, at, message, fix, write })
    }

    /// The source written at `at`, as written. `None` when `at` is not in
    /// the text.
    pub fn written(&self, at: Span) -> Option<&str> {
        let offsets = self.bytes_at(&[at.start, at.end])?;
        self.source.get(*offsets.first()?..*offsets.get(1)?)
    }

    /// Where each of `places` is in [`Cursor::source`], in bytes, in the
    /// same order, counted as the tokens count places: a line break
    /// starts the next line at column 1. The text is walked once for the
    /// cursor, the first time a place is asked for, so each place after
    /// costs one look ([`Offsets`]); `None` when one is not in it.
    fn bytes_at(&self, places: &[Pos]) -> Option<Vec<usize>> {
        let offsets = self.offsets.get_or_init(|| Offsets::of(&self.source));
        places.iter().map(|place| offsets.byte(self.origin, *place)).collect() // unmetered: one look for each place asked for
    }

    /// The operator next on the line, and its level in [`words::LEVELS`].
    fn operator(&self) -> Option<(usize, Operator)> {
        let (_, operator) = words::OPERATORS.iter().find(|(spelled, _)| self.is_mark(spelled) || self.is_word(spelled))?;
        let level = words::LEVELS.iter().position(|operators| operators.contains(operator))?;
        Some((level, *operator))
    }

    /// Operators of [`words::LEVELS`] from `least` up, and `not` when it
    /// binds that loosely: `a + b * c`. Each operator binds the tighter
    /// ones to its right by reading on from the next level up, and a chain
    /// of one level is read by this loop, so a bracket costs one call here
    /// whatever the number of levels. Each operator makes the tree one
    /// level deeper on the left, so each is checked by [`over`] before its
    /// node is made.
    fn binary(&mut self, least: usize) -> Read<Tall<Expr>> {
        let start = self.here();
        // The tightest operator that may still join what is read so far.
        let mut tightest = words::LEVELS.len();
        let mut left = if least <= words::NOT_LEVEL && self.eat_word(words::NOT) {
            self.enter()?;
            let of = self.binary(words::NOT_LEVEL);
            self.leave();
            let of = of?;
            let height = over(self.since(start), &[of.height])?;
            // `not` took every operator from its own level up.
            tightest = words::NOT_LEVEL;
            self.node(start, ExprKind::Not(Box::new(of.value)), height)
        } else {
            self.tall_term()?
        };
        loop {
            let at = self.wrong();
            if words::NOT_LEVEL >= least && words::NOT_LEVEL < tightest && self.is_word(words::IS) {
                left = self.binary_is(start, at, left)?;
                tightest = words::NOT_LEVEL;
                continue;
            }
            let Some((level, operator)) = self.operator().filter(|(level, _)| *level >= least && *level < tightest) else {
                return Ok(left);
            };
            self.advance();
            let right = if operator == Operator::Otherwise {
                // Right-associative `??`: `a ?? b ?? c` parses as `a ?? (b ?? c)`.
                self.enter()?;
                let read = self.binary(level);
                self.leave();
                read?
            } else {
                self.binary(level.saturating_add(1))?
            };
            let height = over(at, &[left.height, right.height])?;
            let kind = ExprKind::Binary { operator, left: Box::new(left.value), right: Box::new(right.value) };
            left = self.node(start, kind, height);
            // Anything tighter was taken by `right`. One level chains on
            // (`a - b - c`) except comparisons, which do not chain.
            tightest = if level == words::NOT_LEVEL { level } else { level.saturating_add(1) };
        }
    }

    /// A value with nothing looser than a leading `-` around it.
    pub fn term(&mut self) -> Read<Expr> {
        Ok(self.tall_term()?.value)
    }

    fn tall_term(&mut self) -> Read<Tall<Expr>> {
        self.enter()?;
        let read = self.term_within();
        self.leave();
        read
    }

    fn term_within(&mut self) -> Read<Tall<Expr>> {
        let start = self.here();
        if self.eat(words::MINUS) {
            let of = self.tall_term()?;
            let height = over(self.since(start), &[of.height])?;
            return Ok(self.node(start, ExprKind::Negative(Box::new(of.value)), height));
        }
        self.postfix(start)
    }

    /// A value and the `.field`, `?.field` and `[index]` after it, read by
    /// a loop. Each makes the tree one level deeper, so each is checked by
    /// [`over`] before its node is made.
    fn postfix(&mut self, start: Pos) -> Read<Tall<Expr>> {
        let mut value = self.primary()?;
        loop {
            let at = self.wrong();
            if self.tight(words::OPEN_LIST) {
                self.advance();
                let index = self.tall_expression()?;
                self.expect(words::CLOSE_LIST)?;
                let height = over(at, &[value.height, index.height])?;
                let kind = ExprKind::Index { of: Box::new(value.value), index: Box::new(index.value), at: false };
                value = self.node(start, kind, height);
                continue;
            }
            let optional = self.is_mark(words::OPTIONAL_DOT);
            if !optional && !self.is_mark(words::DOT) {
                return Ok(value);
            }
            self.advance();
            // `xs.at(i)`: the item at a place, an option.
            if !optional && self.is_word(words::AT) && self.mark_at(1, words::OPEN) && !self.tokens.get(self.index.saturating_add(1)).is_some_and(|placed| placed.spaced) {
                self.advance();
                self.advance();
                let index = self.tall_expression()?;
                self.expect(words::CLOSE)?;
                let height = over(at, &[value.height, index.height])?;
                let kind = ExprKind::Index { of: Box::new(value.value), index: Box::new(index.value), at: true };
                value = self.node(start, kind, height);
                continue;
            }
            let name = self.name("a field's name")?;
            let qualified_call = !optional
                && self.at_call()
                && matches!(
                    &value.value.kind,
                    ExprKind::Name(target)
                        if target.starts_with(|c: char| c.is_ascii_uppercase()) || !self.mark_at(1, words::CLOSE)
                );
            if qualified_call {
                value = self.postfix_qualified_call(start, at, value, name)?;
                continue;
            }
            let height = over(at, &[value.height])?;
            value = self.node(start, ExprKind::Field { of: Box::new(value.value), name, optional }, height);
        }
    }

    #[inline(never)]
    fn binary_is(&mut self, start: Pos, at: Span, left: Tall<Expr>) -> Read<Tall<Expr>> {
        self.advance();
        let (qualifier, variant) = self.is_variant_target()?;
        let height = over(at, &[left.height])?;
        let kind = ExprKind::Is { value: Box::new(left.value), qualifier: qualifier.map(Box::new), variant };
        Ok(self.node(start, kind, height))
    }

    #[inline(never)]
    fn postfix_qualified_call(&mut self, start: Pos, at: Span, value: Tall<Expr>, name: Name) -> Read<Tall<Expr>> {
        let (arguments, mut heights) = self.tall_arguments()?;
        heights.push(value.height);
        let height = over(at, &heights)?;
        let kind = ExprKind::QualifiedCall { target: Box::new(value.value), name, arguments };
        Ok(self.node(start, kind, height))
    }

    fn primary(&mut self) -> Read<Tall<Expr>> {
        let start = self.here();
        let Some(placed) = self.tokens.get(self.index).cloned() else {
            return Err(self.expected(SYNTAX_EXPECTED, "a value"));
        };
        let (kind, height) = match placed.token {
            Token::Number(number) => (ExprKind::Number(number), LEAF),
            Token::Percent(percent) => (ExprKind::Percent(percent), LEAF),
            Token::Rem(rems) => (ExprKind::Rem(rems), LEAF),
            Token::Duration(count, unit) => (ExprKind::Duration { count, unit }, LEAF),
            Token::Time(value, unit) => (ExprKind::Time { value, unit }, LEAF),
            Token::TimeOfDay(hour, minute) => (ExprKind::TimeOfDay { hour, minute }, LEAF),
            Token::Text(text) => (ExprKind::Text(text), LEAF),
            Token::Color(color) => (ExprKind::Color(color), LEAF),
            // Read for the choice whose `?` it follows, which refuses it
            // either way once it knows how it was meant.
            Token::MisreadTime(_) if self.misread_ok => {
                self.misread_ok = false;
                (ExprKind::TimeOfDay { hour: 0, minute: 0 }, LEAF)
            }
            Token::MisreadTime(_) => return Err(time_of_day_form(Span::new(placed.start, placed.end))),
            // A template's values cannot hold another template (the
            // tokens refuse a backtick inside `${ }`), so templates never
            // nest; a value inside one is still held to the limits.
            Token::Template(pieces) => {
                let mut parts = Vec::new();
                let mut heights = Vec::new();
                for piece in pieces {
                    parts.push(match piece {
                        Piece::Text(text) => TemplatePart::Text(text),
                        Piece::Value(tokens, end) => {
                            let first = tokens.first().map_or(end, |placed| placed.start);
                            let mut inner = Cursor {
                                tokens,
                                index: 0,
                                end,
                                last: first,
                                depth: self.depth,
                                type_at: usize::MAX,
                                type_side: Side::BeforeValue,
                                source: Rc::clone(&self.source),
                                origin: self.origin,
                                offsets: Rc::clone(&self.offsets),
                                comments: Rc::clone(&self.comments),
                                // Inside a value written with `if`, the part
                                // is read as more of it, so that value's one
                                // edit rewrites the part too.
                                chosen: std::mem::take(&mut self.chosen),
                                within_if: self.within_if,
                                misread_ok: false,
                            };
                            let read = inner.tall_expression().and_then(|value| inner.finish().map(|()| value));
                            self.chosen = std::mem::take(&mut inner.chosen);
                            let value = read?;
                            heights.push(value.height);
                            TemplatePart::Value(value.value)
                        }
                    });
                }
                (ExprKind::Template(parts), over(Span::new(placed.start, placed.end), &heights)?)
            }
            Token::Mark(mark) if mark == words::OPEN => {
                self.advance();
                let mut inner = self.tall_expression()?;
                self.expect(words::CLOSE)?;
                inner.parenthesized = true;
                return Ok(inner);
            }
            Token::Mark(mark) if mark == words::OPEN_LIST => {
                self.advance();
                let mut items = Vec::new();
                let mut heights = Vec::new();
                while self.another(words::CLOSE_LIST, items.is_empty())? {
                    let item = self.tall_expression()?;
                    heights.push(item.height);
                    items.push(item.value);
                }
                let height = over(self.since(start), &heights)?;
                return Ok(self.node(start, ExprKind::List(items), height));
            }
            // A brace is a mark only after `match` ([`crate::tokens`]).
            Token::Name(name) if name == words::MATCH && self.braced_match() => return self.brace_match(start),
            Token::Name(name) if !words::NOT_VALUES.contains(&name.as_str()) => {
                self.advance();
                let (kind, height) = if name == words::NONE {
                    (ExprKind::None, LEAF)
                } else if name == words::TRUE {
                    (ExprKind::Boolean(true), LEAF)
                } else if name == words::FALSE {
                    (ExprKind::Boolean(false), LEAF)
                } else if self.at_call() {
                    let called = Name { text: name, span: Span::new(start, placed.end) };
                    let (arguments, heights) = self.tall_arguments()?;
                    (ExprKind::Call { name: called, arguments }, over(self.since(start), &heights)?)
                } else {
                    (ExprKind::Name(name), LEAF)
                };
                return Ok(self.node(start, kind, height));
            }
            _ => return Err(self.expected(SYNTAX_EXPECTED, "a value")),
        };
        self.advance();
        Ok(self.node(start, kind, height))
    }

    /// `(value, name=value, x => value)`. The brackets may hold line
    /// breaks: a call whose arguments run over several lines.
    pub fn arguments(&mut self) -> Read<Vec<Argument>> {
        Ok(self.tall_arguments()?.0)
    }

    /// The arguments, and how deep each one's value goes.
    fn tall_arguments(&mut self) -> Read<(Vec<Argument>, Vec<usize>)> {
        let mut arguments = Vec::new();
        let mut heights = Vec::new();
        self.expect(words::OPEN)?;
        while self.another(words::CLOSE, arguments.is_empty())? {
            let start = self.here();
            let name = if self.at_attribute() {
                let name = self.name("a name")?;
                self.expect(words::EQUALS)?;
                Some(name)
            } else {
                None
            };
            let spread = if self.is_mark(words::SPREAD) {
                let spread_start = self.here();
                self.advance();
                Some(self.since(spread_start))
            } else {
                None
            };
            let value_at = self.here();
            let value = if spread.is_none() && matches!(self.peek(0), Some(Token::Name(_))) && self.mark_at(1, words::LAMBDA) {
                let lambda_start = self.here();
                let receives = self.name("a name")?;
                self.expect(words::LAMBDA)?;
                let value = self.tall_expression()?;
                let height = over(self.since(lambda_start), &[value.height])?;
                self.node(lambda_start, ExprKind::Lambda { receives, value: Box::new(value.value) }, height)
            } else {
                self.tall_expression()?
            };
            heights.push(value.height);
            arguments.push(Argument { span: self.since(start), name, spread, value_at, value: value.value });
        }
        Ok((arguments, heights))
    }
}

/// What `parameter.rest` says of a parameter written `…name` at `at`, on
/// the line `line` (its text, and where it starts): the line as written,
/// and the line with the parameter replaced by one value. A `send` or a
/// `source` takes one value with no type, `props`, which the call states
/// with a shape; anything else names each value with its type. The line
/// is read once, so this is linear in it.
fn rest_message(line: (&str, Pos), at: Span, name: &str) -> String {
    let (text, start) = line;
    let text = text.trim_end();
    let host = [words::SEND, words::SOURCE].iter().any(|word| text.split_whitespace().next() == Some(*word));
    let one = if host { "props".to_string() } else { format!("{name}: {}", words::STRING) };
    let column = |pos: Pos| usize::try_from(pos.column.saturating_sub(start.column)).ok();
    let rewritten = match (at.start.line == start.line && at.end.line == start.line, column(at.start), column(at.end)) {
        (true, Some(from), Some(to)) => {
            let chars: Vec<char> = text.chars().collect();
            match (chars.get(..from), chars.get(to..)) {
                (Some(before), Some(after)) => Some(format!("{}{one}{}", before.iter().collect::<String>(), after.iter().collect::<String>())),
                _ => None,
            }
        }
        _ => None,
    };
    match (rewritten, host) {
        (Some(rewritten), true) => format!("`{text}`: Nux has no rest parameter. Take one value, `{rewritten}`, and hand it a shape at the call."),
        (None, true) => "Nux has no rest parameter. Take one value, `props`, and hand it a shape at the call.".to_string(),
        (Some(rewritten), false) => format!("`{text}`: Nux has no rest parameter. Name each value it takes with its type, as `{rewritten}`."),
        (None, false) => format!("Nux has no rest parameter. Name each value it takes with its type, as `{one}`."),
    }
}

/// The type `enum<…>` of `values`, each quoted, in order: `None` when one
/// cannot be quoted ([`words::quoted`]). Linear in the values, which are
/// those of one line.
pub(crate) fn enum_written<'a>(values: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut out = format!("{}{}", words::ENUM, words::ENUM_OPEN);
    for (index, value) in values.into_iter().enumerate() { // unmetered: the values of one line
        if index > 0 {
            out.push_str(words::COMMA);
            out.push(' ');
        }
        out.push_str(&words::quoted(value)?);
    }
    out.push_str(words::ENUM_CLOSE);
    Some(out)
}

/// `enum.member_unquoted` at `at`: an `enum<…>` with no values, or `enum`
/// with none written (`members` `None`), or one whose values include a
/// bare name, the first at `at` (`members`: every value as written, and
/// whether quoting that one is the whole fix). The fix shows the type
/// with every value quoted; the edit quotes the one bare value when it
/// is the only one and its text is no other value's.
fn members_unquoted(at: Span, members: Option<(&[Text], bool)>) -> Box<Refused> {
    use crate::refusals::ENUM_MEMBER_UNQUOTED;
    let Some((members, edit)) = members else {
        let message = format!(
            "an `{}{}…{}` lists the values it holds, each quoted, at least one",
            words::ENUM,
            words::ENUM_OPEN,
            words::ENUM_CLOSE
        );
        return Refused::new(ENUM_MEMBER_UNQUOTED, at, message);
    };
    let bare = members.iter().find(|member| member.span == at).map_or("", |member| member.text.as_str());
    let message = format!(
        "the values of an `{}{}…{}` are quoted text, and `{bare}` is written bare",
        words::ENUM,
        words::ENUM_OPEN,
        words::ENUM_CLOSE
    );
    let mut seen: crate::hashed::HashSet<&str> = crate::hashed::HashSet::new();
    let once = members.iter().map(|member| member.text.as_str()).filter(|text| seen.insert(*text)); // unmetered: the values of one line
    let Some(written) = enum_written(once) else {
        return Refused::new(ENUM_MEMBER_UNQUOTED, at, message);
    };
    let fix = Remedy::written(Written::EnumMemberUnquoted, format!("Write `{written}`."));
    let write = words::quoted(bare).filter(|_| edit).map(|text| Edit { at, text });
    Box::new(Refused { id: ENUM_MEMBER_UNQUOTED.id, at, message, fix, write })
}

/// `option.nested` at `at`, an option written inside an `option<…>` or
/// before a `?` after one.
fn option_nested(at: Span) -> Box<Refused> {
    let message = format!("an `{}<…>` holds a value or `{}`, and this is an option inside one", words::OPTION, words::NONE);
    Refused::new(OPTION_NESTED, at, message)
}

/// `enum.member_twice` at `twice`, the second time a value is written in
/// one `enum<…>`. It has no edit: removing it takes its comma too.
fn member_twice(twice: &Text) -> Box<Refused> {
    use crate::refusals::ENUM_MEMBER_TWICE;
    let shown = words::quoted(&twice.text).unwrap_or_else(|| words::REST.to_string());
    let message = format!("`{shown}` is written twice in this `{}{}…{}`", words::ENUM, words::ENUM_OPEN, words::ENUM_CLOSE);
    let fix = Remedy::written(Written::EnumMemberTwice, format!("Remove the second `{shown}`."));
    Box::new(Refused { id: ENUM_MEMBER_TWICE.id, at: twice.span, message, fix, write: None })
}

#[cfg(test)]
mod tests {
    use super::{Cursor, Pos};

    /// Whether the `match` that starts `text` takes its cases in braces.
    fn braced(text: &str) -> bool {
        Cursor::of(text, Pos { line: 1, column: 1 }).is_ok_and(|cursor| cursor.braced_match())
    }

    /// A field named `match`, read after `.` or `?.`, is no `match` of its
    /// own: the `{` after the whole value is the one the `match` takes.
    #[test]
    fn a_field_named_match_is_no_match() {
        assert!(braced("match record.match { case some(v) => v, case none => \"\" }"));
        assert!(braced("match record?.match { case some(v) => v, case none => \"\" }"));
        assert!(!braced("match record.match"));
        assert!(braced("match (match picked { case some(p) => some(p), case none => none }) { case some(q) => q, case none => \"\" }"));
    }

    /// Each place of a text, counted character by character as the tokens
    /// count places, is found at the byte its character starts at, and the
    /// text's end at its length; a place past a line's break, or before
    /// where the text starts, is not in it.
    #[test]
    fn each_place_is_found_at_its_byte() {
        let origin = Pos { line: 3, column: 7 };
        for text in ["a é\n  ü😀b\n\nc", "x\n", ""] {
            let offsets = super::Offsets::of(text);
            let mut at = origin;
            for (byte, c) in text.char_indices() {
                assert_eq!(offsets.byte(origin, at), Some(byte), "{text:?} at {at:?}");
                at = if c == '\n' { Pos { line: at.line.saturating_add(1), column: 1 } } else { Pos { line: at.line, column: at.column.saturating_add(1) } };
            }
            assert_eq!(offsets.byte(origin, at), Some(text.len()), "{text:?} at its end");
            assert_eq!(offsets.byte(origin, Pos { line: at.line, column: at.column.saturating_add(1) }), None, "{text:?} past its end");
            assert_eq!(offsets.byte(origin, Pos { line: 3, column: 6 }), None, "{text:?} before its start");
        }
        let offsets = super::Offsets::of("ab\ncd");
        assert_eq!(offsets.byte(origin, Pos { line: 3, column: 10 }), None, "past the first line's break");
    }
}
