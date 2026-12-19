//! Suffix-preserving partial completion for streamed `.pr` file writes and edits.
//!
//! Pure and panic-free: operates solely on UTF-8 source slices and [`crate::read::read`],
//! repairing incomplete trailing lines, open `text "..."` literals, unfinished
//! attributes/templates/bracket continuations, and dangling block headers while keeping
//! untouched suffixes intact.

use crate::refusals::{
    ELSE_WITHOUT_IF, FN_NO_BODY, ON_ACTION, SYNTAX_NOTHING_BENEATH, TASK_SCHEDULE,
};
use crate::words;

/// Maximum iterative pruning passes per cut boundary or EOF tail.
const MAX_PRUNE_PASSES: usize = 16;

/// One replacement entry in a streamed or completed `Edit` tool batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditEntry<'a> {
    pub old: &'a str,
    pub new: &'a str,
    pub replace_all: bool,
}

/// Outcome of completing a streamed or completed `Edit` batch against `before`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditCompletion {
    /// Speculative completed file text ready for preview compilation.
    Completed(String),
    /// Every entry in the batch was already present in `before` with zero
    /// remaining eligible occurrences of `old`.
    AlreadyApplied,
    /// A streaming (`!complete`) non-`replace_all` final entry matched `old` more
    /// than once (for example, `replaceAll: true` has not arrived in the JSON stream
    /// yet). Callers should keep the previous valid preview rather than withdrawing.
    AmbiguousPending,
    /// The edit cannot apply (empty `old`, `old == new` on a complete entry,
    /// unmatched `old`, overlap with an earlier entry's written span, ambiguous
    /// non-`replace_all` multi-match once complete, or failed whole-batch
    /// replayability when `complete && edits.len() > 1`).
    Unmatched,
}

/// Completes a streaming `.pr` `Write` prefix into the largest syntactically
/// plausible prefix, closing open `text "..."` literals for live typing, trimming
/// incomplete trailing attributes/templates/bracket continuations, and pruning
/// dangling childless block headers (bounded to at most 16 passes).
pub fn complete_write(partial: &str) -> String {
    if partial.is_empty() {
        return String::new();
    }
    let mut candidate = repair_eof_lexical(partial);
    prune_tail_in_context("", &mut candidate, "");
    candidate
}

/// Single-entry convenience wrapper delegating to [`complete_edits`].
pub fn complete_edit(
    before: &str,
    old: &str,
    partial_new: &str,
    replace_all: bool,
    complete: bool,
) -> EditCompletion {
    complete_edits(
        before,
        &[EditEntry {
            old,
            new: partial_new,
            replace_all,
        }],
        complete,
    )
}

/// Batch-aware edit completer matching `apply_replacements` and `still_to_replace`
/// semantics:
/// - Tracks earlier written byte spans across `edits[..len-1]` for overlap rejection.
/// - Excludes occurrences of `old` already contained inside an existing copy of `new`.
/// - Distinguishes [`EditCompletion::AlreadyApplied`] from [`EditCompletion::Unmatched`],
///   preserving earlier successful entries in `edits[]`.
/// - Returns [`EditCompletion::AmbiguousPending`] when `!complete` and the final
///   non-`replace_all` entry has >1 eligible match.
/// - Runs whole-batch replayability validation when `complete && edits.len() > 1`.
/// - When `!complete`, tries the exact suffix-preserving multi-range splice first and
///   repairs only cut boundaries that produced read refusals.
pub fn complete_edits(
    before: &str,
    edits: &[EditEntry<'_>],
    complete: bool,
) -> EditCompletion {
    if edits.is_empty() {
        return EditCompletion::Unmatched;
    }
    let mut contents = before.to_owned();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut any_replaced = false;

    for (index, entry) in edits.iter().enumerate() {
        let is_last = index.saturating_add(1) == edits.len();
        let (old, new) = (entry.old, entry.new);
        if old.is_empty() {
            return EditCompletion::Unmatched;
        }
        if old == new {
            if complete || !is_last {
                return EditCompletion::Unmatched;
            }
            if contents.contains(old) {
                continue;
            }
            return EditCompletion::Unmatched;
        }

        let found = still_to_replace(&contents, old, new);
        let applied = !new.is_empty() && contents.contains(new);
        if found.is_empty() {
            if applied {
                continue;
            }
            return EditCompletion::Unmatched;
        }
        if found.len() > 1 && !entry.replace_all {
            if !complete && is_last {
                return EditCompletion::AmbiguousPending;
            }
            return EditCompletion::Unmatched;
        }
        if overlaps_written(&spans, &found, old.len()) {
            return EditCompletion::Unmatched;
        }

        if complete || !is_last {
            let Some((after, moved)) = apply_matches(&contents, &spans, &found, old.len(), new)
            else {
                return EditCompletion::Unmatched;
            };
            contents = after;
            spans = moved;
            any_replaced = true;
        } else {
            return complete_partial_final_entry(&contents, &found, old.len(), new);
        }
    }

    if !any_replaced {
        return EditCompletion::AlreadyApplied;
    }

    if complete && edits.len() > 1 {
        for entry in edits {
            if !still_to_replace(&contents, entry.old, entry.new).is_empty() {
                return EditCompletion::Unmatched;
            }
            if !entry.new.is_empty() && !contents.contains(entry.new) {
                return EditCompletion::Unmatched;
            }
        }
    }

    EditCompletion::Completed(contents)
}

/// Byte offsets where `old` occurs in `contents`, excluding any occurrence already
/// covered by an existing copy of `new` (when `new.contains(old)`).
fn still_to_replace(contents: &str, old: &str, new: &str) -> Vec<usize> {
    if old.is_empty() {
        return Vec::new();
    }
    let made = if !new.is_empty() && new.contains(old) {
        let mut made = Vec::new();
        let mut from = 0usize;
        while let Some(tail) = contents.get(from..) {
            let Some(at) = tail.find(new) else {
                break;
            };
            let pos = from.saturating_add(at);
            made.push(pos);
            let step = contents
                .get(pos..)
                .and_then(|s| s.chars().next())
                .map_or(1, char::len_utf8);
            from = pos.saturating_add(step);
        }
        made
    } else {
        Vec::new()
    };

    let mut copy = 0usize;
    contents
        .match_indices(old)
        .map(|(offset, _)| offset)
        .filter(|&start| {
            let match_end = start.saturating_add(old.len());
            while let Some(&copy_start) = made.get(copy) {
                if copy_start.saturating_add(new.len()) < match_end {
                    copy = copy.saturating_add(1);
                } else {
                    break;
                }
            }
            !made.get(copy).is_some_and(|&copy_start| copy_start <= start)
        })
        .collect()
}

/// Returns `true` if any match `(start..start + old_len)` overlaps an earlier
/// entry's written span.
fn overlaps_written(spans: &[(usize, usize)], found: &[usize], old_len: usize) -> bool {
    let mut span = 0usize;
    for &start in found {
        while spans.get(span).is_some_and(|&(_, end)| end <= start) {
            span = span.saturating_add(1);
        }
        let match_end = start.saturating_add(old_len);
        if spans
            .get(span)
            .is_some_and(|&(span_start, _)| span_start < match_end)
        {
            return true;
        }
    }
    false
}

/// Applies all non-overlapping `found` replacements in one forward pass and updates
/// the sorted written-span list.
fn apply_matches(
    contents: &str,
    spans: &[(usize, usize)],
    found: &[usize],
    old_len: usize,
    new: &str,
) -> Option<(String, Vec<(usize, usize)>)> {
    let mut after = String::with_capacity(contents.len());
    let mut moved = Vec::with_capacity(spans.len().saturating_add(found.len()));
    let mut kept = 0usize;
    let mut span = 0usize;
    let mut delta: isize = 0;

    let shift_pos = |pos: usize, shift: isize| -> Option<usize> {
        let base = isize::try_from(pos).ok()?;
        usize::try_from(base.checked_add(shift)?).ok()
    };

    let new_len_i = isize::try_from(new.len()).ok()?;
    let old_len_i = isize::try_from(old_len).ok()?;
    let step_delta = new_len_i.checked_sub(old_len_i)?;

    for &start in found {
        while let Some(&(span_start, span_end)) = spans.get(span) {
            if span_end <= start {
                moved.push((shift_pos(span_start, delta)?, shift_pos(span_end, delta)?));
                span = span.saturating_add(1);
            } else {
                break;
            }
        }
        after.push_str(contents.get(kept..start)?);
        let new_start = after.len();
        after.push_str(new);
        let new_end = after.len();
        moved.push((new_start, new_end));
        kept = start.checked_add(old_len)?;
        delta = delta.checked_add(step_delta)?;
    }

    for &(span_start, span_end) in spans.get(span..)? {
        moved.push((shift_pos(span_start, delta)?, shift_pos(span_end, delta)?));
    }
    after.push_str(contents.get(kept..)?);
    Some((after, moved))
}

/// Splices the final streaming entry across all matched positions (`found`), trying
/// the exact suffix-preserving splice first and repairing only cut boundaries that
/// produce `crate::read::read` refusals.
fn complete_partial_final_entry(
    contents: &str,
    found: &[usize],
    old_len: usize,
    partial_new: &str,
) -> EditCompletion {
    let mut spliced = String::with_capacity(contents.len());
    let mut cut_ranges: Vec<(usize, usize)> = Vec::with_capacity(found.len());
    let mut kept = 0usize;

    for &start in found {
        let Some(before_match) = contents.get(kept..start) else {
            return EditCompletion::Unmatched;
        };
        spliced.push_str(before_match);
        let cut_start = spliced.len();
        spliced.push_str(partial_new);
        let cut_end = spliced.len();
        cut_ranges.push((cut_start, cut_end));
        let Some(next_kept) = start.checked_add(old_len) else {
            return EditCompletion::Unmatched;
        };
        kept = next_kept;
    }
    let Some(tail) = contents.get(kept..) else {
        return EditCompletion::Unmatched;
    };
    spliced.push_str(tail);

    let parsed = crate::read::read(&spliced);
    if parsed.refusals.is_empty() {
        return EditCompletion::Completed(spliced);
    }

    let line_starts = line_start_offsets(&spliced);
    let refused_indices: Vec<usize> = cut_ranges
        .iter()
        .enumerate()
        .filter_map(|(idx, &(cut_start, cut_end))| {
            let start_line = line_number_at(&line_starts, cut_start);
            let end_line = line_number_at(&line_starts, cut_end);
            let cut_slice = spliced.get(cut_start..cut_end).unwrap_or_default();
            let has_open_lex = has_unclosed_lexical_state(cut_slice);
            let next_line = if has_open_lex {
                end_line.saturating_add(1)
            } else {
                end_line
            };
            let touched = parsed.refusals.iter().any(|refusal| {
                refusal.at.end.line >= start_line && refusal.at.start.line <= next_line
            });
            touched.then_some(idx)
        })
        .collect();

    if refused_indices.is_empty() {
        return EditCompletion::Completed(spliced);
    }

    // Repair refused cuts right-to-left so earlier offsets stay valid.
    let mut working = spliced;
    for &idx in refused_indices.iter().rev() {
        let Some(&(cut_start, cut_end)) = cut_ranges.get(idx) else {
            continue;
        };
        working = repair_cut_in_working(&working, cut_start, cut_end);
    }

    EditCompletion::Completed(working)
}

/// Repairs a single refused cut `cut_start..cut_end` inside `working`, keeping all
/// lines before the cut's opening line and all lines after the cut's ending line
/// untouched.
fn repair_cut_in_working(working: &str, cut_start: usize, cut_end: usize) -> String {
    let line_start = working
        .get(..cut_start)
        .and_then(|prefix| prefix.rfind('\n').map(|pos| pos.saturating_add(1)))
        .unwrap_or(0);
    let line_end_after_cut = working
        .get(cut_end..)
        .and_then(|suffix| suffix.find('\n').map(|pos| cut_end.saturating_add(pos)))
        .unwrap_or(working.len());

    let before_line = working.get(..line_start).unwrap_or_default();
    let region_before_cut = working.get(line_start..cut_end).unwrap_or_default();
    let tail_same_line = working.get(cut_end..line_end_after_cut).unwrap_or_default();
    let after_line = working.get(line_end_after_cut..).unwrap_or_default();

    // Attempt 1: if there is an inline suffix on the same line after the cut, try
    // repairing the inserted tail while keeping `tail_same_line` intact.
    if !tail_same_line.is_empty() {
        let mut repaired_prefix = repair_eof_lexical(region_before_cut);
        let suffix_with_tail = format!("{tail_same_line}{after_line}");
        prune_tail_in_context(before_line, &mut repaired_prefix, &suffix_with_tail);
        let candidate = join_cut_parts(before_line, &repaired_prefix, &suffix_with_tail);
        if !cut_has_refusal(&candidate, before_line, &repaired_prefix, tail_same_line) {
            return candidate;
        }
    }

    // Attempt 2: repair `region_before_cut` dropping only the broken remainder of
    // that cut line while preserving every subsequent line (`after_line`).
    let mut repaired = repair_eof_lexical(region_before_cut);
    prune_tail_in_context(before_line, &mut repaired, after_line);
    join_cut_parts(before_line, &repaired, after_line)
}

/// Joins `before_line + middle + after_line`, avoiding a redundant leading newline
/// when `middle` was pruned down to empty between two line boundaries.
fn join_cut_parts(before_line: &str, middle: &str, after_line: &str) -> String {
    let mut out = String::with_capacity(
        before_line
            .len()
            .saturating_add(middle.len())
            .saturating_add(after_line.len()),
    );
    out.push_str(before_line);
    if middle.is_empty() {
        if let Some(stripped) = after_line.strip_prefix("\r\n") {
            out.push_str(stripped);
        } else if let Some(stripped) = after_line.strip_prefix('\n') {
            out.push_str(stripped);
        } else {
            out.push_str(after_line);
        }
    } else {
        out.push_str(middle);
        out.push_str(after_line);
    }
    out
}

fn cut_has_refusal(
    candidate: &str,
    before_line: &str,
    middle: &str,
    tail_same_line: &str,
) -> bool {
    let parsed = crate::read::read(candidate);
    if parsed.refusals.is_empty() {
        return false;
    }
    let start_line = count_newlines(before_line).saturating_add(1);
    let end_line = start_line
        .saturating_add(count_newlines(middle))
        .saturating_add(count_newlines(tail_same_line));
    parsed
        .refusals
        .iter()
        .any(|r| r.at.end.line >= start_line && r.at.start.line <= end_line)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Within {
    Code,
    Text,
    Template,
    Value,
    ValueText,
}

struct LexScan {
    within: Within,
    escaped: bool,
    open_quote_byte: Option<usize>,
    open_template_byte: Option<usize>,
    /// Unclosed `(` or `[` stack storing `(line_start_byte, char_byte_offset)`.
    open_brackets: Vec<(usize, usize)>,
}

fn scan_lex(source: &str) -> LexScan {
    let mut within = Within::Code;
    let mut escaped = false;
    let mut open_quote_byte: Option<usize> = None;
    let mut open_template_byte: Option<usize> = None;
    let mut open_brackets: Vec<(usize, usize)> = Vec::new();

    let mut line_start = 0usize;
    let mut at_line_indent = true;
    let mut in_comment = false;

    let mut chars = source.char_indices().peekable();
    while let Some((byte, c)) = chars.next() {
        if c == '\n' {
            within = Within::Code;
            escaped = false;
            open_quote_byte = None;
            open_template_byte = None;
            in_comment = false;
            line_start = byte.saturating_add(1);
            at_line_indent = true;
            continue;
        }
        if in_comment {
            continue;
        }
        if at_line_indent {
            if c == ' ' || c == '\t' || c == '\r' {
                continue;
            }
            if c == '/' && chars.peek().is_some_and(|&(_, next)| next == '/') {
                in_comment = true;
                at_line_indent = false;
                continue;
            }
            at_line_indent = false;
        }
        if escaped {
            escaped = false;
            continue;
        }
        within = match within {
            Within::Code if c == words::QUOTE => {
                open_quote_byte = Some(byte);
                Within::Text
            }
            Within::Code if c == words::TEMPLATE => {
                open_template_byte = Some(byte);
                Within::Template
            }
            Within::Code if words::OPENERS.contains(&c) => {
                open_brackets.push((line_start, byte));
                Within::Code
            }
            Within::Code if words::CLOSERS.contains(&c) => {
                open_brackets.pop();
                Within::Code
            }
            Within::Code => Within::Code,
            state @ (Within::Text | Within::Template | Within::ValueText)
                if c == words::ESCAPE =>
            {
                escaped = true;
                state
            }
            Within::Text if c == words::QUOTE => {
                open_quote_byte = None;
                Within::Code
            }
            Within::Template | Within::Value if c == words::TEMPLATE => {
                open_template_byte = None;
                Within::Code
            }
            Within::Template
                if c == words::TEMPLATE_VALUE
                    && chars
                        .peek()
                        .is_some_and(|&(_, next)| next == words::TEMPLATE_VALUE_OPEN) =>
            {
                chars.next();
                Within::Value
            }
            Within::Value if c == words::TEMPLATE_VALUE_CLOSE => Within::Template,
            Within::Value if c == words::QUOTE => Within::ValueText,
            Within::ValueText if c == words::QUOTE => Within::Value,
            other => other,
        };
    }

    LexScan {
        within,
        escaped,
        open_quote_byte,
        open_template_byte,
        open_brackets,
    }
}

fn has_unclosed_lexical_state(source: &str) -> bool {
    let scan = scan_lex(source);
    !matches!(scan.within, Within::Code) || !scan.open_brackets.is_empty()
}

/// Repairs open lexical constructs at the end of `fragment` (unclosed multi-line
/// `(`/`[` continuation, open `"..."` literal, open backtick template, or unclosed
/// `(`/`[` on the final line).
fn repair_eof_lexical(fragment: &str) -> String {
    let scan = scan_lex(fragment);
    let last_line_start = fragment
        .rfind('\n')
        .map_or(0, |pos| pos.saturating_add(1));

    // If an unclosed `(` or `[` opened on an earlier line, drop the entire
    // unfinished multi-line bracket continuation group back to that line.
    if let Some(&(opener_line_start, _)) = scan.open_brackets.first()
        && opener_line_start < last_line_start
    {
        return trim_trailing_newline_before(fragment, opener_line_start);
    }

    let before_last = fragment.get(..last_line_start).unwrap_or_default();
    let last_line = fragment.get(last_line_start..).unwrap_or_default();
    let last_line_no_cr = last_line.strip_suffix('\r').unwrap_or(last_line);
    if last_line_no_cr.trim().is_empty() || last_line_no_cr.trim_start().starts_with("//") {
        return fragment.to_owned();
    }

    let repaired_last = match scan.within {
        Within::Text => {
            let local_quote = scan
                .open_quote_byte
                .and_then(|pos| pos.checked_sub(last_line_start))
                .unwrap_or(0);
            let before_quote = last_line_no_cr.get(..local_quote).unwrap_or_default();
            if before_quote.trim() == words::TEXT && scan.open_brackets.is_empty() {
                // Live-typing `text "..."` literal: strip trailing lone `\` and close `"`.
                let mut closed = if scan.escaped {
                    last_line_no_cr
                        .strip_suffix(words::ESCAPE)
                        .unwrap_or(last_line_no_cr)
                        .to_owned()
                } else {
                    last_line_no_cr.to_owned()
                };
                closed.push(words::QUOTE);
                Some(closed)
            } else if before_quote.ends_with('=') {
                // Incomplete trailing attribute value `attr="...`: trim that attribute.
                trim_token_containing(last_line_no_cr, local_quote)
            } else {
                // Assignment (`state title = "Hel`) or other quoted value: close `"`.
                let mut closed = if scan.escaped {
                    last_line_no_cr
                        .strip_suffix(words::ESCAPE)
                        .unwrap_or(last_line_no_cr)
                        .to_owned()
                } else {
                    last_line_no_cr.to_owned()
                };
                closed.push(words::QUOTE);
                Some(closed)
            }
        }
        Within::Template | Within::Value | Within::ValueText => {
            let local_tpl = scan
                .open_template_byte
                .and_then(|pos| pos.checked_sub(last_line_start))
                .unwrap_or(0);
            trim_token_containing(last_line_no_cr, local_tpl)
        }
        Within::Code => {
            if let Some(&(_, bracket_byte)) = scan.open_brackets.first() {
                let local_bracket = bracket_byte.saturating_sub(last_line_start);
                trim_token_containing(last_line_no_cr, local_bracket)
            } else {
                Some(last_line_no_cr.to_owned())
            }
        }
    };

    match repaired_last {
        Some(line) => {
            let mut out = String::with_capacity(before_last.len().saturating_add(line.len()));
            out.push_str(before_last);
            out.push_str(&line);
            out
        }
        None => trim_trailing_newline_before(fragment, last_line_start),
    }
}

/// Walks backward from `byte_in_line` to drop the incomplete whitespace-separated
/// token containing it; returns `None` if nothing non-whitespace remains.
fn trim_token_containing(line: &str, byte_in_line: usize) -> Option<String> {
    let prefix = line.get(..byte_in_line).unwrap_or_default();
    let token_start = prefix
        .rfind(|c: char| c == ' ' || c == '\t')
        .map_or(0, |pos| pos.saturating_add(1));
    let kept = line.get(..token_start).unwrap_or_default().trim_end();
    if kept.is_empty() {
        None
    } else {
        Some(kept.to_owned())
    }
}

/// Drops the final whitespace-separated token (outside quotes/templates/brackets)
/// from `line`, returning `None` if fewer than two non-empty tokens remain.
fn trim_last_token(line: &str) -> Option<String> {
    let trimmed = line.trim_end();
    if trimmed.is_empty() {
        return None;
    }
    let indent_len = trimmed
        .len()
        .saturating_sub(trimmed.trim_start_matches([' ', '\t']).len());
    let body = trimmed.get(indent_len..).unwrap_or_default();

    let mut within = Within::Code;
    let mut escaped = false;
    let mut brackets: usize = 0;
    let mut last_split: Option<usize> = None;

    let mut chars = body.char_indices().peekable();
    while let Some((byte, c)) = chars.next() {
        if escaped {
            escaped = false;
            continue;
        }
        match within {
            Within::Code => {
                if c == words::QUOTE {
                    within = Within::Text;
                } else if c == words::TEMPLATE {
                    within = Within::Template;
                } else if words::OPENERS.contains(&c) {
                    brackets = brackets.saturating_add(1);
                } else if words::CLOSERS.contains(&c) {
                    brackets = brackets.saturating_sub(1);
                } else if (c == ' ' || c == '\t') && brackets == 0 {
                    last_split = Some(byte);
                }
            }
            Within::Text => {
                if c == words::ESCAPE {
                    escaped = true;
                } else if c == words::QUOTE {
                    within = Within::Code;
                }
            }
            Within::Template => {
                if c == words::ESCAPE {
                    escaped = true;
                } else if c == words::TEMPLATE {
                    within = Within::Code;
                } else if c == words::TEMPLATE_VALUE
                    && chars
                        .peek()
                        .is_some_and(|&(_, next)| next == words::TEMPLATE_VALUE_OPEN)
                {
                    chars.next();
                    within = Within::Value;
                }
            }
            Within::Value => {
                if c == words::TEMPLATE {
                    within = Within::Code;
                } else if c == words::TEMPLATE_VALUE_CLOSE {
                    within = Within::Template;
                } else if c == words::QUOTE {
                    within = Within::ValueText;
                }
            }
            Within::ValueText => {
                if c == words::ESCAPE {
                    escaped = true;
                } else if c == words::QUOTE {
                    within = Within::Value;
                }
            }
        }
    }

    let split_in_body = last_split?;
    let end = indent_len.saturating_add(split_in_body);
    let kept = trimmed.get(..end)?.trim_end();
    if kept.is_empty() {
        None
    } else {
        Some(kept.to_owned())
    }
}

/// Iteratively prunes trailing broken lines and dangling childless headers inside
/// `middle` while evaluating `before_line + middle + after_line` through
/// [`crate::read::read`], bounded to [`MAX_PRUNE_PASSES`] passes.
fn prune_tail_in_context(before_line: &str, middle: &mut String, after_line: &str) {
    let base_line = count_newlines(before_line).saturating_add(1);
    let mut trimmed_token_once = false;

    for _ in 0..MAX_PRUNE_PASSES {
        let Some((last_start, last_end, last_line_num)) = last_code_line_in_middle(middle, base_line)
        else {
            middle.clear();
            return;
        };

        // Check for dangling childless `else` / `else if ...` or bare trailing `=`
        // at the end of the cut region (when `after_line` does not indent deeper).
        let last_text = middle.get(last_start..last_end).unwrap_or_default();
        if is_dangling_tail_header(last_text, after_line) {
            *middle = trim_trailing_newline_before(middle, last_start);
            trimmed_token_once = false;
            continue;
        }

        let full = join_cut_parts(before_line, middle, after_line);
        let parsed = crate::read::read(&full);
        if parsed.refusals.is_empty() {
            return;
        }

        // Find any refusal whose span touches the last code line in `middle`.
        let refusal_on_last = parsed
            .refusals
            .iter()
            .find(|r| r.at.start.line <= last_line_num && r.at.end.line >= last_line_num);

        let Some(refusal) = refusal_on_last else {
            return;
        };

        // Before dropping the cut line, try trimming an incomplete trailing token
        // (e.g., `column gap=12 bg=#` -> `column gap=12`) unless the refusal is a
        // header-needs-children diagnostic.
        if !trimmed_token_once && !is_header_prunable_id(refusal.id) {
            trimmed_token_once = true;
            if let Some(shorter) = trim_last_token(last_text) {
                let mut trial = String::with_capacity(middle.len());
                trial.push_str(middle.get(..last_start).unwrap_or_default());
                trial.push_str(&shorter);
                let trial_full = join_cut_parts(before_line, &trial, after_line);
                let trial_parsed = crate::read::read(&trial_full);
                let still_refused = trial_parsed
                    .refusals
                    .iter()
                    .any(|r| r.at.start.line <= last_line_num && r.at.end.line >= last_line_num);
                if !still_refused {
                    *middle = trial;
                    continue;
                }
            }
        }

        // Drop the refused trailing line (and any trailing comments/blank lines
        // beneath it within `middle`), then re-check the new trailing line.
        *middle = trim_trailing_newline_before(middle, last_start);
        trimmed_token_once = false;
    }
}

fn is_header_prunable_id(id: &str) -> bool {
    id == SYNTAX_NOTHING_BENEATH.id
        || id == TASK_SCHEDULE.id
        || id == FN_NO_BODY.id
        || id == ELSE_WITHOUT_IF.id
        || id == ON_ACTION.id
}

/// Returns `true` when `line` is a dangling `else` / `else if ...` or ends with a
/// bare `=` outside quotes and `after_line` does not supply indented children.
fn is_dangling_tail_header(line: &str, after_line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let line_indent = line
        .len()
        .saturating_sub(line.trim_start_matches([' ', '\t']).len());
    let has_indented_child_after = next_code_line_indent(after_line)
        .is_some_and(|next_indent| next_indent > line_indent);
    if has_indented_child_after {
        return false;
    }
    if trimmed == words::ELSE || trimmed.starts_with("else ") || trimmed.starts_with("else\t") {
        return true;
    }
    // Bare trailing `=` (e.g., `state count =`) outside quotes — NOT inline `attr=`.
    if (trimmed == "=" || trimmed.ends_with(" =") || trimmed.ends_with("\t="))
        && !has_unclosed_lexical_state(line)
    {
        return true;
    }
    false
}

/// Returns the indentation (leading space/tab byte count) of the first non-blank,
/// non-comment line in `after_line`, if any.
fn next_code_line_indent(after_line: &str) -> Option<usize> {
    for raw in after_line.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let indent = line
            .len()
            .saturating_sub(line.trim_start_matches([' ', '\t']).len());
        return Some(indent);
    }
    None
}

/// Finds the last non-blank, non-comment line inside `middle`, returning
/// `(start_byte_in_middle, end_byte_no_newline, one_based_line_number)`.
fn last_code_line_in_middle(middle: &str, base_line: u32) -> Option<(usize, usize, u32)> {
    let mut offset = 0usize;
    let mut line_num = base_line;
    let mut found: Option<(usize, usize, u32)> = None;

    for piece in middle.split_inclusive('\n') {
        let content = piece
            .strip_suffix('\n')
            .unwrap_or(piece);
        let content_no_cr = content.strip_suffix('\r').unwrap_or(content);
        let trimmed = content_no_cr.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("//") {
            found = Some((offset, offset.saturating_add(content_no_cr.len()), line_num));
        }
        offset = offset.saturating_add(piece.len());
        if piece.ends_with('\n') {
            line_num = line_num.saturating_add(1);
        }
    }
    found
}

/// Truncates `text` before `cut_byte`, also stripping a single preceding line break
/// (`\n` or `\r\n`) so dropping a trailing line does not leave a dangling empty line.
fn trim_trailing_newline_before(text: &str, cut_byte: usize) -> String {
    let prefix = text.get(..cut_byte).unwrap_or_default();
    let trimmed = prefix
        .strip_suffix("\r\n")
        .or_else(|| prefix.strip_suffix('\n'))
        .unwrap_or(prefix);
    trimmed.to_owned()
}

fn line_start_offsets(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(idx.saturating_add(1));
        }
    }
    starts
}

fn line_number_at(line_starts: &[usize], byte_offset: usize) -> u32 {
    let idx = line_starts.partition_point(|&start| start <= byte_offset);
    u32::try_from(idx.max(1)).unwrap_or(u32::MAX)
}

fn count_newlines(text: &str) -> u32 {
    let count = text.bytes().filter(|&b| b == b'\n').count();
    u32::try_from(count).unwrap_or(u32::MAX)
}
