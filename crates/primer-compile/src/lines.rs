//! Text into a tree of lines. Indentation is the only block syntax: two
//! spaces a level. A bracket left open carries its line on over the lines
//! indented beneath it, so a call's arguments may run over several lines.
//!
//! A line whose text, past its indentation, starts with `//` is a comment
//! ([`Comment`]). A comment never changes what a file means: it is taken
//! out before any indentation decides anything (where a block ends, where
//! a bracket's lines end, how deep a line is, whether its indentation is
//! right), so its own indentation is any and counts toward no limit. It is
//! kept on the next line of code in the file, whatever that line's
//! indentation, or, after the last, apart ([`lines`]). Between two lines a
//! bracket carries on it is kept on that line, and stands in its text as an
//! empty line, so every place after it is where it was written; between
//! the last of them and the next line of code, it goes with that line. A
//! line that starts with `--` is refused as a comment written the wrong way
//! (`comment.dashes`) and is otherwise one. `--` after code on a line is
//! refused with the same id where the line's code is read
//! ([`crate::tokens`]).
//!
//! A `{` at the end of a line, outside quotes, opens a block in other
//! languages; Nux refuses it where the line is read. The line that closes
//! that block, one that starts with `}` at the same indent, is left out
//! here, so one block written with braces is refused once, at its `{`,
//! and not again at its `}`. The lines beneath an `} else {` go with the
//! line that opened the block, which is refused with all it holds.

use crate::foreign::{BLOCK_CLOSE, BLOCK_OPEN};
use crate::limits::MAX_LEVELS;
use crate::refusals::{Edit, LIMIT_LEVELS, SYNTAX_BAD_INDENT};
use crate::syntax::{Comment, Pos, Refused, Span, along};
use crate::words;

/// One line as written, without its indentation, and the lines under it.
/// A line that leaves a bracket open holds the following lines too, with
/// their line breaks and their indentation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub start: Pos,
    /// Just past the last character of its text.
    pub end: Pos,
    pub text: String,
    pub children: Vec<Line>,
    /// The comments above it, since the line of code before, and those
    /// among the lines a bracket carries it on over, in order.
    pub comments: Vec<Comment>,
    /// Whether its indentation, or that of a line a bracket carries it on
    /// over, was refused, so that where it is placed is a guess. The
    /// reader takes the line as refused, however it reads.
    pub displaced: bool,
}

impl Line {
    /// From the line's start to the end of the last line beneath it.
    pub fn block(&self) -> Span {
        let mut end = self.end;
        let mut last = self.children.last();
        while let Some(line) = last {
            end = end.max(line.end);
            last = line.children.last();
        }
        Span::new(self.start, end)
    }

    /// The line's own text, without what is beneath it.
    pub fn own(&self) -> Span {
        Span::new(self.start, self.end)
    }
}

fn count(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
}

fn number(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1)
}

/// What [`lines`] gives: the tree of lines, the comments after the last
/// line of code, and where each line of code is.
pub(crate) struct Tree {
    pub top: Vec<Line>,
    pub after: Vec<Comment>,
    /// Each line of code's own text ([`Line::own`]), in file order: where
    /// a refused line is among them decides which blocks it leaves
    /// incomplete ([`crate::syntax::File::left`]).
    pub codes: Vec<Span>,
}

/// The tree of lines of `source`, and the comments after its last line of
/// code. Every character is looked at once.
pub(crate) fn lines(source: &str, refusals: &mut Vec<Refused>) -> Tree {
    let raw: Vec<&str> = source.lines().collect();
    let mut flat: Vec<(usize, Line)> = Vec::new();
    // The comments read since the last line of code, for the next.
    let mut pending: Vec<Comment> = Vec::new();
    // Whether the line before was refused for sitting too deep, so the
    // lines beneath it go with it and are not refused again.
    let mut too_deep = false;
    // The indents of the lines that end with a `{` whose block is still
    // open, innermost last.
    let mut braces: Vec<usize> = Vec::new();
    let mut index = 0usize;
    while let Some(text) = raw.get(index) {
        if text.trim().is_empty() {
            index = index.saturating_add(1);
            continue;
        }
        let indent = indent_of(text);
        let margin = text.get(..indent).unwrap_or_default();
        let start = Pos::new(number(index), count(margin).saturating_add(1));
        if let Some(comment) = comment(text, indent, start, refusals) {
            pending.push(comment);
            index = index.saturating_add(1);
            continue;
        }
        if closes_brace(text.get(indent..).unwrap_or_default(), indent, &mut braces) {
            index = index.saturating_add(1);
            continue;
        }
        // The line's own text, past its indentation: where a refusal of
        // its indentation or depth is.
        let written = along(start, count(text.get(indent..).unwrap_or_default().trim_end()));
        let deepest = flat.last().map_or(0, |(level, _)| level.saturating_add(1));
        let mut level = indent / 2;
        let deeper_than_read = level >= MAX_LEVELS;
        let mut displaced = false;
        if deeper_than_read {
            if !too_deep {
                let message = format!("lines nest at most {MAX_LEVELS} levels deep, and this line sits at level {}", level.saturating_add(1));
                refusals.push(*Refused::new(LIMIT_LEVELS, written, message));
            }
        } else if margin.contains('\t') || indent % 2 == 1 || level > deepest {
            refusals.push(*bad_indent(written));
            level = level.min(deepest);
            displaced = true;
        }
        too_deep = deeper_than_read;

        let mut body = text.get(indent..).unwrap_or_default().trim_end().to_string();
        let mut end = Pos::new(start.line, start.column.saturating_add(count(&body)));
        index = index.saturating_add(1);
        let mut above = indent;
        let mut comments = std::mem::take(&mut pending);
        // What is open is carried from line to line, so each character of
        // a line that carries on is looked at once, not again for every
        // line after it.
        let mut open = Open::default();
        open.read(&body);
        if open.opens_block(&body) {
            braces.push(indent);
        }
        // Comments read while a bracket is open, before it is known whether
        // the next line of code carries this one on or starts another.
        let mut held: Vec<Comment> = Vec::new();
        while open.brackets > 0 {
            let Some(following) = raw.get(index) else { break };
            if following.trim().is_empty() {
                break;
            }
            let inner = indent_of(following);
            let margin = following.get(..inner).unwrap_or_default();
            let at = Pos::new(number(index), count(margin).saturating_add(1));
            // A comment is taken out before its indentation is looked at.
            if let Some(comment) = comment(following, inner, at, refusals) {
                held.push(comment);
                index = index.saturating_add(1);
                continue;
            }
            let rest = following.get(inner..).unwrap_or_default();
            let closes = rest.starts_with(words::CLOSERS);
            if inner < indent || (inner == indent && !closes) {
                break;
            }
            // This line carries the bracket on, so the comments before it
            // are inside: each an empty line in its place, so that what
            // follows is where it was written.
            for _ in &held {
                body.push('\n');
                open.read("\n");
            }
            comments.append(&mut held);
            body.push('\n');
            open.read("\n");
            index = index.saturating_add(1);
            if !deeper_than_read && (margin.contains('\t') || inner % 2 == 1 || inner > above.saturating_add(2)) {
                refusals.push(*bad_indent(along(at, count(rest.trim_end()))));
                displaced = true;
            }
            above = inner;
            let kept = following.trim_end();
            body.push_str(kept);
            open.read(kept);
            end = Pos::new(at.line, count(kept).saturating_add(1));
        }
        // Comments after the last line a bracket carries on go with the
        // next line of code.
        pending.append(&mut held);
        if deeper_than_read {
            // What was above a line not read goes with it.
            continue;
        }
        flat.push((level, Line { start, end, text: body, children: Vec::new(), comments, displaced }));
    }
    let codes = flat.iter().map(|(_, line)| line.own()).collect();
    Tree { top: nest(flat), after: pending, codes }
}

/// The comment `text` is, when its text past `indent` starts with `//`,
/// at `at`. A line that starts with `--` is refused, and is a comment
/// otherwise, so what is below it is read as if it were written right.
fn comment(text: &str, indent: usize, at: Pos, refusals: &mut Vec<Refused>) -> Option<Comment> {
    let rest = text.get(indent..).unwrap_or_default();
    let span = along(at, count(rest));
    let written = if let Some(after) = rest.strip_prefix(words::COMMENT) {
        after
    } else if let Some(after) = rest.strip_prefix(words::DASHES) {
        refusals.push(*Refused::comment_dashes(span));
        after
    } else {
        return None;
    };
    Some(Comment { span, text: written.to_string() })
}

/// Whether the line whose text past its indentation is `own`, at
/// `indent`, closes the block of a line above that ended with `{`: it
/// starts with `}` at that line's indent. It is left out, and when it opens
/// another (`} else {`), that one is open in its place. `braces` holds the
/// indents of the blocks still open; any the line ends are let go.
fn closes_brace(own: &str, indent: usize, braces: &mut Vec<usize>) -> bool {
    let closing = own.starts_with(BLOCK_CLOSE);
    while braces.last().is_some_and(|open| *open > indent || (*open == indent && !closing)) {
        braces.pop();
    }
    if !closing || braces.last() != Some(&indent) {
        return false;
    }
    braces.pop();
    let mut open = Open::default();
    let own = own.trim_end();
    open.read(own);
    if open.opens_block(own) {
        braces.push(indent);
    }
    true
}

/// The edit that writes `source`, indented with tabs, as the same file
/// indented two spaces a level: each tab in a line's indentation as two
/// spaces, over the lines from the first indented with a tab to the last;
/// and the whole file so written. None when the levels cannot be known:
/// the file has a carriage return, or a line of code or comment is
/// indented with a space (so tabs and spaces mix, and a tab is not
/// surely one level). Whether the file so written reads as its author
/// meant is the reader's to judge ([`crate::read`]). Linear in the file:
/// one pass, and one writing of it.
pub(crate) fn tabs_as_spaces(source: &str) -> Option<(Edit, String)> {
    if source.contains('\r') {
        return None;
    }
    let margin = |line: &str| line.get(..indent_of(line)).unwrap_or_default().to_string();
    let written = |line: &str| !line.trim().is_empty();
    let mut tabbed: Option<(usize, usize)> = None;
    for (index, line) in source.split('\n').enumerate() {
        let margin = margin(line);
        if written(line) && margin.contains(' ') {
            return None;
        }
        if written(line) && margin.contains('\t') {
            tabbed = Some(tabbed.map_or((index, index), |(first, _)| (first, index)));
        }
    }
    let (first, last) = tabbed?;
    let spaced = |line: &str| if written(line) { format!("{}{}", margin(line).replace('\t', "  "), line.get(indent_of(line)..).unwrap_or_default()) } else { line.to_string() };
    let rows: Vec<&str> = source.split('\n').collect();
    let text = rows.get(first..=last)?.iter().map(|line| spaced(line)).collect::<Vec<_>>().join("\n");
    let whole = rows.iter().enumerate().map(|(index, line)| if (first..=last).contains(&index) { spaced(line) } else { line.to_string() }).collect::<Vec<_>>().join("\n");
    let end = Pos::new(number(last), count(rows.get(last)?).saturating_add(1));
    Some((Edit { at: Span::new(Pos::new(number(first), 1), end), text }, whole))
}

/// A line indented wrongly, at its text.
fn bad_indent(at: Span) -> Box<Refused> {
    Refused::new(SYNTAX_BAD_INDENT, at, "expected each level indented by two spaces, one level at a time, with no tabs")
}

/// The bytes of spaces and tabs a line starts with.
pub(crate) fn indent_of(text: &str) -> usize {
    text.len().saturating_sub(text.trim_start_matches([' ', '\t']).len())
}

/// Where a line's text has got to as it is read: how many brackets are
/// still open, not counting anything inside quotes, and whether it is
/// inside quotes. Quoted text inside a template's `${ }` is followed too,
/// so a quoted backtick does not end the template. A line break ends any
/// quotes. Text is read in pieces, a line at a time.
#[derive(Default)]
struct Open {
    brackets: i64,
    within: Within,
    /// Whether the last character read was an escape inside quotes, so
    /// the next one is taken as it is.
    escaped: bool,
}

#[derive(Clone, Copy, Default)]
enum Within {
    #[default]
    Code,
    Text,
    Template,
    Value,
    ValueText,
}

impl Open {
    /// Whether `text`, just read, ends with a `{` outside quotes.
    fn opens_block(&self, text: &str) -> bool {
        matches!(self.within, Within::Code) && text.ends_with(BLOCK_OPEN)
    }

    fn read(&mut self, text: &str) {
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if self.escaped {
                self.escaped = false;
                continue;
            }
            self.within = match self.within {
                Within::Code if c == words::QUOTE => Within::Text,
                Within::Code if c == words::TEMPLATE => Within::Template,
                Within::Code if words::OPENERS.contains(&c) => {
                    self.brackets = self.brackets.saturating_add(1);
                    Within::Code
                }
                Within::Code if words::CLOSERS.contains(&c) => {
                    self.brackets = self.brackets.saturating_sub(1);
                    Within::Code
                }
                Within::Code => Within::Code,
                _ if c == '\n' => Within::Code,
                within @ (Within::Text | Within::Template | Within::ValueText) if c == words::ESCAPE => {
                    self.escaped = true;
                    within
                }
                Within::Text if c == words::QUOTE => Within::Code,
                Within::Template | Within::Value if c == words::TEMPLATE => Within::Code,
                Within::Template if c == words::TEMPLATE_VALUE && chars.peek() == Some(&words::TEMPLATE_VALUE_OPEN) => {
                    chars.next();
                    Within::Value
                }
                Within::Value if c == words::TEMPLATE_VALUE_CLOSE => Within::Template,
                Within::Value if c == words::QUOTE => Within::ValueText,
                Within::ValueText if c == words::QUOTE => Within::Value,
                other => other,
            };
        }
    }
}

/// The lines nested by level.
fn nest(flat: Vec<(usize, Line)>) -> Vec<Line> {
    let mut roots = Vec::new();
    let mut open: Vec<(usize, Line)> = Vec::new();
    for (level, line) in flat {
        while open.last().is_some_and(|(above, _)| *above >= level) {
            close(&mut open, &mut roots);
        }
        open.push((level, line));
    }
    while !open.is_empty() {
        close(&mut open, &mut roots);
    }
    roots
}

fn close(open: &mut Vec<(usize, Line)>, roots: &mut Vec<Line>) {
    let Some((_, line)) = open.pop() else { return };
    match open.last_mut() {
        Some((_, parent)) => parent.children.push(line),
        None => roots.push(line),
    }
}
