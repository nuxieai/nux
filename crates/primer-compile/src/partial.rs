//! Suffix-preserving partial completion for streamed `.pr` file writes and edits.
//!
//! Pure and panic-free: operates solely on UTF-8 source slices and [`crate::read::read`],
//! repairing incomplete trailing lines, open `text "..."` literals, unfinished
//! attributes/templates/bracket continuations, and dangling block headers while keeping
//! untouched suffixes intact. All replacement and repair outputs are bounded by
//! [`crate::limits::MAX_SOURCE_BYTES`], overlapping copy detection uses linear-time KMP,
//! and batched repair across `replaceAll` matches runs in a bounded number of whole-file
//! reads (`O(file_bytes)`).

use crate::limits::MAX_SOURCE_BYTES;
use crate::refusals::{
    ELSE_WITHOUT_IF, FN_NO_BODY, ON_ACTION, SYNTAX_NOTHING_BENEATH, TASK_SCHEDULE,
};
use crate::words;

/// Maximum iterative pruning passes per `complete_write` or `complete_edits` call.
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
    /// unmatched `old`, overlap with an earlier entry's written span, output
    /// exceeding [`MAX_SOURCE_BYTES`], ambiguous non-`replace_all` multi-match
    /// once complete, or failed whole-batch replayability when
    /// `complete && edits.len() > 1`).
    Unmatched,
}

/// Completes a streaming `.pr` `Write` prefix into the largest syntactically
/// plausible prefix `<= MAX_SOURCE_BYTES`, closing open `text "..."` literals for
/// live typing, trimming incomplete trailing attributes/templates/bracket
/// continuations, and pruning dangling childless block headers (bounded to at most
/// 16 passes).
pub fn complete_write(partial: &str) -> String {
    if partial.is_empty() {
        return String::new();
    }
    let bounded = truncate_to_utf8_limit(partial, MAX_SOURCE_BYTES);
    let mut candidate = repair_eof_lexical(bounded);
    if candidate.len() > MAX_SOURCE_BYTES {
        let last_line_start = candidate
            .rfind('\n')
            .map_or(0, |pos| pos.saturating_add(1));
        candidate = trim_trailing_newline_before(&candidate, last_line_start);
        if candidate.len() > MAX_SOURCE_BYTES {
            candidate = truncate_to_utf8_limit(&candidate, MAX_SOURCE_BYTES).to_owned();
        }
    }
    prune_tail_in_context("", &mut candidate, "");
    candidate
}

fn truncate_to_utf8_limit(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default()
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
/// - Excludes occurrences of `old` already contained inside an existing copy of `new`
///   using linear-time overlapping search.
/// - Distinguishes [`EditCompletion::AlreadyApplied`] from [`EditCompletion::Unmatched`],
///   preserving earlier successful entries in `edits[]`.
/// - Returns [`EditCompletion::AmbiguousPending`] when `!complete` and the final
///   non-`replace_all` entry has >1 eligible match.
/// - Runs whole-batch replayability validation when `complete && edits.len() > 1`.
/// - Bounds every replacement and repaired output against [`MAX_SOURCE_BYTES`].
/// - When `!complete`, preserves line boundaries, restores consumed newlines, preserves
///   inline suffixes, and repairs refused regions in batched linear passes.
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
            return complete_partial_final_entry(&contents, &found, old, new);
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

/// Computes the exact post-replacement byte length using checked arithmetic and
/// rejects expansions that overflow or exceed [`MAX_SOURCE_BYTES`].
fn projected_len(
    contents_len: usize,
    match_count: usize,
    old_len: usize,
    new_len: usize,
) -> Option<usize> {
    let removed = match_count.checked_mul(old_len)?;
    let added = match_count.checked_mul(new_len)?;
    let final_len = contents_len.checked_sub(removed)?.checked_add(added)?;
    (final_len <= MAX_SOURCE_BYTES).then_some(final_len)
}

/// Linear-time (`O(haystack.len() + needle.len())`) overlapping byte search using
/// the KMP prefix function. Since both `haystack` and `needle` are valid UTF-8,
/// every byte match starts on a UTF-8 character boundary.
fn find_all_overlapping(haystack: &str, needle: &str) -> Vec<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return Vec::new();
    }

    let mut lps = vec![0usize; n.len()];
    let mut len = 0usize;
    let mut i = 1usize;
    while i < n.len() {
        if n.get(i) == n.get(len) {
            len = len.saturating_add(1);
            if let Some(slot) = lps.get_mut(i) {
                *slot = len;
            }
            i = i.saturating_add(1);
        } else if len > 0 {
            len = lps.get(len.saturating_sub(1)).copied().unwrap_or(0);
        } else {
            i = i.saturating_add(1);
        }
    }

    let mut matches = Vec::new();
    let mut j = 0usize;
    for (idx, &byte) in h.iter().enumerate() {
        while j > 0 && n.get(j) != Some(&byte) {
            j = lps.get(j.saturating_sub(1)).copied().unwrap_or(0);
        }
        if n.get(j) == Some(&byte) {
            j = j.saturating_add(1);
            if j == n.len() {
                if let Some(start) = idx.saturating_add(1).checked_sub(n.len()) {
                    matches.push(start);
                }
                j = lps.get(j.saturating_sub(1)).copied().unwrap_or(0);
            }
        }
    }
    matches
}

/// Byte offsets where `old` occurs in `contents`, excluding any occurrence already
/// covered by an existing copy of `new` (when `new.contains(old)`).
fn still_to_replace(contents: &str, old: &str, new: &str) -> Vec<usize> {
    if old.is_empty() {
        return Vec::new();
    }
    let made = if !new.is_empty() && new.contains(old) {
        find_all_overlapping(contents, new)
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
/// the sorted written-span list, rejecting outputs over [`MAX_SOURCE_BYTES`].
fn apply_matches(
    contents: &str,
    spans: &[(usize, usize)],
    found: &[usize],
    old_len: usize,
    new: &str,
) -> Option<(String, Vec<(usize, usize)>)> {
    let final_len = projected_len(contents.len(), found.len(), old_len, new.len())?;
    let mut after = String::with_capacity(final_len);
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

/// Builds a spliced string replacing every `start..start+old_len` in `found`
/// with `replacement`, returning `(spliced, cut_ranges)` or `None` if size
/// exceeds [`MAX_SOURCE_BYTES`].
fn splice_all(
    contents: &str,
    found: &[usize],
    old_len: usize,
    replacement: &str,
) -> Option<(String, Vec<(usize, usize)>)> {
    let final_len = projected_len(contents.len(), found.len(), old_len, replacement.len())?;
    let mut spliced = String::with_capacity(final_len);
    let mut cut_ranges: Vec<(usize, usize)> = Vec::with_capacity(found.len());
    let mut kept = 0usize;

    for &start in found {
        spliced.push_str(contents.get(kept..start)?);
        let cut_start = spliced.len();
        spliced.push_str(replacement);
        let cut_end = spliced.len();
        cut_ranges.push((cut_start, cut_end));
        kept = start.checked_add(old_len)?;
    }
    spliced.push_str(contents.get(kept..)?);
    Some((spliced, cut_ranges))
}

/// Returns the sorted `(start_line, end_line, prefix_max_end, refusal_id)` table
/// from `read(&source)`. `prefix_max_end` makes [`first_refusal_in_range`] exact
/// across arbitrarily nested multi-line refusals in `O(log F)` amortized time.
fn refusal_spans(source: &str) -> Vec<(u32, u32, u32, &'static str)> {
    let parsed = crate::read::read(source);
    let mut raw: Vec<(u32, u32, &'static str)> = parsed
        .refusals
        .iter()
        .map(|r| (r.at.start.line, r.at.end.line, r.id))
        .collect();
    raw.sort_unstable_by_key(|&(start, end, _)| (start, end));
    let mut max_end = 0u32;
    raw.into_iter()
        .map(|(start, end, id)| {
            max_end = max_end.max(end);
            (start, end, max_end, id)
        })
        .collect()
}

/// Finds a refusal overlapping `[start_line, end_line]` in a sorted refusal table
/// augmented with `prefix_max_end`.
fn first_refusal_in_range(
    refusals: &[(u32, u32, u32, &'static str)],
    start_line: u32,
    end_line: u32,
) -> Option<&'static str> {
    let upper = refusals.partition_point(|&(r_start, _, _, _)| r_start <= end_line);
    let mut i = upper;
    while i > 0 {
        i = i.saturating_sub(1);
        let Some(&(_, r_end, prefix_max_end, id)) = refusals.get(i) else {
            break;
        };
        if prefix_max_end < start_line {
            break;
        }
        if r_end >= start_line {
            return Some(id);
        }
    }
    None
}

/// Precomputed per-line offsets enabling O(1) line start, line end, and trailing
/// non-whitespace checks across arbitrarily many same-line matches.
struct LineIndex {
    starts: Vec<usize>,
    /// Byte offset immediately after the last non-whitespace byte (`!= ' ', '\t', '\r'`)
    /// on each 0-based line (equal to `starts[i]` for blank lines).
    last_non_ws: Vec<usize>,
}

impl LineIndex {
    fn of(source: &str) -> Self {
        let mut starts = vec![0usize];
        let mut last_non_ws = Vec::new();
        let mut cur_last = 0usize;

        for (idx, &byte) in source.as_bytes().iter().enumerate() {
            if byte == b'\n' {
                last_non_ws.push(cur_last);
                let next_start = idx.saturating_add(1);
                starts.push(next_start);
                cur_last = next_start;
            } else if byte != b' ' && byte != b'\t' && byte != b'\r' {
                cur_last = idx.saturating_add(1);
            }
        }
        last_non_ws.push(cur_last);

        Self {
            starts,
            last_non_ws,
        }
    }

    fn line_of(&self, byte_offset: usize) -> u32 {
        let idx = self.starts.partition_point(|&start| start <= byte_offset);
        u32::try_from(idx.max(1)).unwrap_or(u32::MAX)
    }

    /// O(1) `(line_start_byte, line_end_byte_no_newline)` for a 1-based line number.
    fn bounds(&self, source: &str, one_based_line: u32) -> (usize, usize) {
        let idx = usize::try_from(one_based_line.saturating_sub(1)).unwrap_or(0);
        let start = self.starts.get(idx).copied().unwrap_or(0);
        let next_start = self
            .starts
            .get(idx.saturating_add(1))
            .copied()
            .unwrap_or(source.len());
        let end = if next_start > start
            && source.as_bytes().get(next_start.saturating_sub(1)) == Some(&b'\n')
        {
            let before_nl = next_start.saturating_sub(1);
            if before_nl > start
                && source.as_bytes().get(before_nl.saturating_sub(1)) == Some(&b'\r')
            {
                before_nl.saturating_sub(1)
            } else {
                before_nl
            }
        } else {
            next_start
        };
        (start, end)
    }

    /// O(1) check whether any non-whitespace byte appears after `byte_offset` on
    /// `one_based_line`.
    fn has_non_ws_after(&self, one_based_line: u32, byte_offset: usize) -> bool {
        let idx = usize::try_from(one_based_line.saturating_sub(1)).unwrap_or(0);
        self.last_non_ws
            .get(idx)
            .is_some_and(|&last| last > byte_offset)
    }
}

/// Finds all balanced multi-line `(`/`[` bracket spans `(open_byte, close_byte, open_line, close_line)`
/// in a single O(N) pass, sorted by `open_byte`, so cuts inside an existing multi-line
/// continuation detect refusals on the enclosing closing delimiter (e.g. `]` on the next line).
fn multiline_bracket_spans(source: &str, lines: &LineIndex) -> Vec<(usize, usize, u32, u32)> {
    let mut within = Within::Code;
    let mut escaped = false;
    let mut at_line_indent = true;
    let mut in_comment = false;
    let mut stack: Vec<(usize, u32)> = Vec::new();
    let mut spans: Vec<(usize, usize, u32, u32)> = Vec::new();

    let mut chars = source.char_indices().peekable();
    while let Some((byte, c)) = chars.next() {
        if c == '\n' {
            within = Within::Code;
            escaped = false;
            in_comment = false;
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
            Within::Code if c == words::QUOTE => Within::Text,
            Within::Code if c == words::TEMPLATE => Within::Template,
            Within::Code if words::OPENERS.contains(&c) => {
                stack.push((byte, lines.line_of(byte)));
                Within::Code
            }
            Within::Code if words::CLOSERS.contains(&c) => {
                if let Some((open_byte, open_line)) = stack.pop() {
                    let close_line = lines.line_of(byte);
                    if close_line > open_line {
                        spans.push((open_byte, byte.saturating_add(1), open_line, close_line));
                    }
                }
                Within::Code
            }
            Within::Code => Within::Code,
            state @ (Within::Text | Within::Template | Within::ValueText)
                if c == words::ESCAPE =>
            {
                escaped = true;
                state
            }
            Within::Text if c == words::QUOTE => Within::Code,
            Within::Template | Within::Value if c == words::TEMPLATE => Within::Code,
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
    spans.sort_unstable_by_key(|&(open_byte, close_byte, _, _)| (open_byte, close_byte));
    spans
}

/// Identifies indices in `cut_ranges` whose lines (or enclosing multi-line bracket
/// continuation) touch a refusal in `refusals` or whose last code line is a dangling
/// childless header, using O(1) indexed line checks (`LineIndex`) and a single
/// monotonic `O(B + C)` sweep over sorted nested bracket spans.
fn find_refused_cuts(
    spliced: &str,
    lines: &LineIndex,
    cut_ranges: &[(usize, usize)],
    refusals: &[(u32, u32, u32, &'static str)],
    old_ends_with_newline: bool,
    replacement_has_open_lex: bool,
) -> Vec<usize> {
    let bracket_spans = if refusals.is_empty() {
        Vec::new()
    } else {
        multiline_bracket_spans(spliced, lines)
    };
    let mut b_idx = 0usize;
    let mut active_brackets: Vec<(usize, u32, u32)> = Vec::new();
    let mut last_checked_dangling_key: Option<(u32, u32)> = None;
    let mut last_dangling = false;

    cut_ranges
        .iter()
        .enumerate()
        .filter_map(|(idx, &(cut_start, cut_end))| {
            let effective_end =
                cut_effective_end(spliced, cut_start, cut_end, old_ends_with_newline);

            // Monotonic O(B + C) sweep: advance bracket spans opening at or before
            // `cut_start`, and pop spans that already closed before `cut_start`.
            while let Some(&(open_byte, close_byte, open_line, close_line)) =
                bracket_spans.get(b_idx)
            {
                if open_byte <= cut_start {
                    if close_byte >= cut_start {
                        active_brackets.push((close_byte, open_line, close_line));
                    }
                    b_idx = b_idx.saturating_add(1);
                } else {
                    break;
                }
            }
            while active_brackets
                .last()
                .is_some_and(|&(close_byte, _, _)| close_byte < cut_start)
            {
                active_brackets.pop();
            }

            let start_line = lines.line_of(cut_start);
            let end_line = lines.line_of(effective_end);
            let mut check_start = start_line;
            let mut check_end = if replacement_has_open_lex {
                end_line.saturating_add(1)
            } else {
                end_line
            };
            // Outermost enclosing bracket is the bottom of the nested stack.
            if let Some(&(close_byte, enc_start, enc_end)) = active_brackets.first()
                && effective_end <= close_byte
            {
                check_start = check_start.min(enc_start);
                check_end = check_end.max(enc_end);
            }
            if first_refusal_in_range(refusals, check_start, check_end).is_some() {
                return Some(idx);
            }

            // O(1) check: if non-whitespace remains after the cut on its ending line,
            // it cannot be a dangling childless block header.
            if lines.has_non_ws_after(end_line, effective_end) {
                return None;
            }
            let key = (start_line, end_line);
            if last_checked_dangling_key == Some(key) {
                return last_dangling.then_some(idx);
            }
            let (region_start, _) = lines.bounds(spliced, start_line);
            let (_, end_line_end) = lines.bounds(spliced, end_line);
            let cut_region = spliced.get(region_start..effective_end).unwrap_or_default();
            let after_end = spliced.get(end_line_end..).unwrap_or_default();
            // Inspect the last non-blank, non-comment code line in the cut region so
            // `if ready\n        ` and `if ready\n      // note` are caught.
            let dangling = last_code_line_in_middle(cut_region, start_line)
                .and_then(|(ls, le, _)| cut_region.get(ls..le))
                .is_some_and(|last_code_line| is_dangling_tail_header(last_code_line, after_end));
            last_checked_dangling_key = Some(key);
            last_dangling = dangling;
            dangling.then_some(idx)
        })
        .collect()
}

/// Strips a trailing line break from `cut_end` ONLY when `old_ends_with_newline` is
/// true (meaning the line after `\n` is an untouched sibling line, NOT an inline
/// suffix displaced onto a new line by a newly inserted `\n`).
fn cut_effective_end(
    spliced: &str,
    cut_start: usize,
    cut_end: usize,
    old_ends_with_newline: bool,
) -> usize {
    if old_ends_with_newline
        && cut_end > cut_start
        && spliced.as_bytes().get(cut_end.saturating_sub(1)) == Some(&b'\n')
    {
        let before_nl = cut_end.saturating_sub(1);
        if before_nl > cut_start
            && spliced.as_bytes().get(before_nl.saturating_sub(1)) == Some(&b'\r')
        {
            before_nl.saturating_sub(1)
        } else {
            before_nl
        }
    } else {
        cut_end
    }
}

/// Returns `true` when `text` ends with an odd number of consecutive `\`, meaning
/// a trailing incomplete escape sequence that would escape an existing closing `"`.
fn has_trailing_odd_backslashes(text: &str) -> bool {
    let count = text.bytes().rev().take_while(|&b| b == b'\\').count();
    count % 2 == 1
}

/// One disjoint line-bounded repair region tracked across batched passes.
struct RepairRegion {
    start: usize,
    end: usize,
    /// Trailing untouched bytes on the final line of this region (after a single cut).
    tail_len: usize,
    /// Individual `(cut_start_rel, cut_end_rel)` ranges inside this region so
    /// incomplete single-line tokens (including parenthesized expressions and
    /// zero-width cuts) can be excised cleanly without dropping untouched attributes.
    cut_spans: Vec<(usize, usize)>,
    /// True when the cut sits inside a single-line balanced-bracket or multi-cut
    /// attribute token where token excision preserves untouched sibling attributes.
    can_excise_tokens: bool,
    trimmed_token_once: bool,
    done: bool,
}

/// Splices the final streaming entry across all matched positions (`found`), restoring
/// consumed newlines first, trying the exact suffix-preserving splice and trailing-escape
/// adjustment, closing any unbalanced enclosing bracket whose closer was inside `old`,
/// and repairing remaining refused regions in batched disjoint linear passes bounded to
/// at most [`MAX_PRUNE_PASSES`] whole-file reads total.
fn complete_partial_final_entry(
    contents: &str,
    found: &[usize],
    old: &str,
    partial_new: &str,
) -> EditCompletion {
    // Reject oversized base inputs up front so no fallback path can ever return
    // a string exceeding `MAX_SOURCE_BYTES`.
    if contents.len() > MAX_SOURCE_BYTES {
        return EditCompletion::Unmatched;
    }
    let old_len = old.len();
    let old_ends_with_newline = old.ends_with('\n');
    let old_trailing_space = old
        .chars()
        .next_back()
        .filter(|&c| c == ' ' || c == '\t');

    // If `old` ended with a line break and `partial_new` does not end with one yet:
    // - When `partial_new` is non-empty, restore `\n` so trailing comments/spaces
    //   never swallow or re-indent the untouched sibling line.
    // - When `partial_new` is empty AND any match starts mid-line (preserving leading
    //   indentation before `old`), restore `\n` so that indentation does not merge
    //   into the following sibling line and corrupt its indent.
    let mid_line_match = found.iter().any(|&start| {
        start > 0 && contents.as_bytes().get(start.saturating_sub(1)) != Some(&b'\n')
    });
    let need_restored_nl = old_ends_with_newline
        && !partial_new.ends_with('\n')
        && (!partial_new.is_empty() || mid_line_match);

    let base_replacement: String;
    let primary_new: &str = if need_restored_nl {
        base_replacement = format!("{partial_new}\n");
        &base_replacement
    } else if let Some(sep) = old_trailing_space
        && !partial_new.is_empty()
        && !partial_new.ends_with([' ', '\t', '\n'])
    {
        // Restore a consumed trailing horizontal separator (`"width=12 "` -> `"width=16 "`)
        // so concatenating `partial_new` with the untouched inline suffix does not merge tokens.
        base_replacement = format!("{partial_new}{sep}");
        &base_replacement
    } else {
        partial_new
    };

    let Some((raw_spliced, raw_cuts)) = splice_all(contents, found, old_len, primary_new) else {
        return EditCompletion::Unmatched;
    };
    let raw_lines = LineIndex::of(&raw_spliced);
    let raw_refusals = refusal_spans(&raw_spliced);
    let raw_open_lex = has_unclosed_lexical_state(primary_new);
    let raw_bad = find_refused_cuts(
        &raw_spliced,
        &raw_lines,
        &raw_cuts,
        &raw_refusals,
        old_ends_with_newline,
        raw_open_lex,
    );
    let before_refusals_empty = if raw_refusals.is_empty() {
        true
    } else {
        refusal_spans(contents).is_empty()
    };
    if raw_bad.is_empty()
        && !has_newly_unclosed_enclosing_bracket(contents, &raw_spliced, &raw_cuts)
        && (!before_refusals_empty || raw_refusals.is_empty())
    {
        return EditCompletion::Completed(raw_spliced);
    }

    // If `partial_new` ended with a trailing lone `\` escape, try stripping it
    // against the existing inline suffix before synthesizing quotes or dropping text.
    let (mut working, mut lines, cut_ranges, bad_indices) =
        if has_trailing_odd_backslashes(partial_new) {
            let mut stripped = partial_new.to_owned();
            stripped.pop();
            if old_ends_with_newline
                && !stripped.ends_with('\n')
                && (!stripped.is_empty() || mid_line_match)
            {
                stripped.push('\n');
            } else if let Some(sep) = old_trailing_space
                && !stripped.is_empty()
                && !stripped.ends_with([' ', '\t', '\n'])
            {
                stripped.push(sep);
            }
            let Some((alt_spliced, alt_cuts)) = splice_all(contents, found, old_len, &stripped)
            else {
                return EditCompletion::Unmatched;
            };
            let alt_lines = LineIndex::of(&alt_spliced);
            let alt_refusals = refusal_spans(&alt_spliced);
            let alt_open_lex = has_unclosed_lexical_state(&stripped);
            let alt_bad = find_refused_cuts(
                &alt_spliced,
                &alt_lines,
                &alt_cuts,
                &alt_refusals,
                old_ends_with_newline,
                alt_open_lex,
            );
            if alt_bad.is_empty()
                && !has_newly_unclosed_enclosing_bracket(contents, &alt_spliced, &alt_cuts)
                && (!before_refusals_empty || alt_refusals.is_empty())
            {
                return EditCompletion::Completed(alt_spliced);
            }
            if alt_bad.len() <= raw_bad.len() {
                (alt_spliced, alt_lines, alt_cuts, alt_bad)
            } else {
                (raw_spliced, raw_lines, raw_cuts, raw_bad)
            }
        } else {
            (raw_spliced, raw_lines, raw_cuts, raw_bad)
        };

    // If replacing `old` removed a closing bracket (`]`/`)`) for an enclosing
    // multi-line continuation opened before a cut (e.g. `old = "2\n  ]"`,
    // `partial_new = "3"`), try restoring those missing closers at the cut boundary.
    if let Some(closed_brackets) =
        try_close_enclosing_brackets(contents, &working, &cut_ranges, old_ends_with_newline)
    {
        if closed_brackets.len() > MAX_SOURCE_BYTES {
            return EditCompletion::Unmatched;
        }
        let closed_refusals = refusal_spans(&closed_brackets);
        if closed_refusals.is_empty() {
            return EditCompletion::Completed(closed_brackets);
        }
    }

    // Build strictly disjoint line-bounded regions using O(1) indexed line bounds.
    let mut regions: Vec<RepairRegion> = Vec::with_capacity(bad_indices.len());
    for idx in bad_indices {
        let Some(&(cut_start, cut_end)) = cut_ranges.get(idx) else {
            continue;
        };
        // A zero-width deletion of an entire newline-terminated line (`cut_start == cut_end`
        // at column 0 of the following untouched line) must NEVER pull that untouched
        // following line into a repair region. Let the final readability check fall back
        // to `contents` if deleting the parent line broke its children.
        if old_ends_with_newline
            && cut_start == cut_end
            && (cut_start == 0 || working.as_bytes().get(cut_start.saturating_sub(1)) == Some(&b'\n'))
        {
            continue;
        }
        let start_line = lines.line_of(cut_start);
        let (line_start, _) = lines.bounds(&working, start_line);
        let ends_at_sibling_nl = old_ends_with_newline
            && cut_end > cut_start
            && working.as_bytes().get(cut_end.saturating_sub(1)) == Some(&b'\n');
        let (line_end, tail_len, eff_end) = if ends_at_sibling_nl {
            let eff = cut_effective_end(&working, cut_start, cut_end, true);
            (eff, 0usize, eff)
        } else {
            let end_line = lines.line_of(cut_end);
            let (_, end_line_end) = lines.bounds(&working, end_line);
            (end_line_end, end_line_end.saturating_sub(cut_end), cut_end)
        };

        if let Some(prev) = regions.last_mut()
            && line_start <= prev.end
        {
            prev.cut_spans.push((
                cut_start.saturating_sub(prev.start),
                eff_end.saturating_sub(prev.start),
            ));
            prev.end = prev.end.max(line_end);
            prev.tail_len = 0;
            prev.can_excise_tokens = true;
        } else {
            let single_line = !working
                .get(line_start..line_end)
                .unwrap_or_default()
                .contains('\n');
            // For a single-line cut inside a parenthesized attribute expression
            // (e.g. `column width=(12. + 3) height=20 opacity=1`), token excision
            // removes ONLY that containing `width=(...)` attribute while keeping
            // untouched attributes on both sides.
            let cut_inside_inline_brackets = single_line
                && tail_len > 0
                && !scan_lex(working.get(line_start..cut_start).unwrap_or_default())
                    .open_brackets
                    .is_empty();
            regions.push(RepairRegion {
                start: line_start,
                end: line_end,
                tail_len,
                cut_spans: vec![(
                    cut_start.saturating_sub(line_start),
                    eff_end.saturating_sub(line_start),
                )],
                can_excise_tokens: cut_inside_inline_brackets,
                trimmed_token_once: false,
                done: false,
            });
        }
    }

    // Pass 0: batched lexical repair across all disjoint regions in ONE linear pass.
    // For multi-cut lines or single-line cuts inside balanced inline brackets, excise
    // only the broken top-level tokens covering the cuts.
    let Some(repaired_pass0) = rebuild_with_regions(&working, &mut regions, |region, slice| {
        if region.can_excise_tokens && !slice.contains('\n') {
            let excised = excise_cut_tokens_on_line(slice, &region.cut_spans);
            region.cut_spans.clear();
            region.can_excise_tokens = false;
            region.tail_len = 0;
            return excised;
        }
        region.cut_spans.clear();
        region.can_excise_tokens = false;
        if region.tail_len > 0 && region.tail_len <= slice.len() {
            let split = slice.len().saturating_sub(region.tail_len);
            let before_cut = slice.get(..split).unwrap_or_default();
            let tail = slice.get(split..).unwrap_or_default();
            // Only preserve inline `tail` directly when `before_cut` doesn't insert
            // a new line break right in front of `tail` (which would leave `tail`
            // dangling on a badly indented new line).
            if before_cut.ends_with('\n') {
                region.tail_len = 0;
                return repair_eof_lexical(before_cut);
            }
            let repaired_before = repair_eof_lexical(before_cut);
            let mut out = String::with_capacity(repaired_before.len().saturating_add(tail.len()));
            out.push_str(&repaired_before);
            out.push_str(tail);
            out
        } else {
            repair_eof_lexical(slice)
        }
    }) else {
        return EditCompletion::Unmatched;
    };
    working = repaired_pass0;

    // Bounded batched pruning loop: at most MAX_PRUNE_PASSES whole-file reads total.
    for _ in 0..MAX_PRUNE_PASSES {
        if regions.iter().all(|r| r.done) {
            break;
        }
        let refusals = refusal_spans(&working);
        lines = LineIndex::of(&working);
        let mut any_changed = false;

        let Some(next_working) = rebuild_with_regions(&working, &mut regions, |region, slice| {
            if region.done {
                return slice.to_owned();
            }
            if slice.is_empty() {
                region.done = true;
                return String::new();
            }
            let r_start_line = lines.line_of(region.start);
            let r_end_line = lines.line_of(region.end);
            let refusal_id = first_refusal_in_range(&refusals, r_start_line, r_end_line);
            let after_region = working.get(region.end..).unwrap_or_default();

            if let Some(id) = refusal_id {
                any_changed = true;
                // Step 1 (with inline suffix): trim an incomplete trailing token from
                // the inserted prefix BEFORE dropping the untouched inline suffix so
                // `text "New" width=` + ` id="hi"` becomes `text "New" id="hi"`.
                if region.tail_len > 0 && region.tail_len <= slice.len() {
                    let split = slice.len().saturating_sub(region.tail_len);
                    let before_cut = slice.get(..split).unwrap_or_default();
                    let tail = slice.get(split..).unwrap_or_default();
                    if !region.trimmed_token_once
                        && !is_header_prunable_id(id)
                        && let Some((ls, le, _)) =
                            last_code_line_in_middle(before_cut, r_start_line)
                        && let Some(last_prefix_line) = before_cut.get(ls..le)
                        && let Some(shorter) = trim_last_token(last_prefix_line)
                    {
                        region.trimmed_token_once = true;
                        let prefix = before_cut.get(..ls).unwrap_or_default();
                        let mut out = String::with_capacity(
                            prefix
                                .len()
                                .saturating_add(shorter.len())
                                .saturating_add(tail.len()),
                        );
                        out.push_str(prefix);
                        out.push_str(&shorter);
                        out.push_str(tail);
                        return out;
                    }
                    // Step 2 (with inline suffix): if trimming the prefix didn't clear
                    // the refusal, drop the broken same-line tail while preserving every
                    // subsequent line (`after_region`).
                    region.tail_len = 0;
                    region.trimmed_token_once = false;
                    return repair_eof_lexical(before_cut);
                }

                let Some((ls, le, _)) = last_code_line_in_middle(slice, r_start_line) else {
                    region.done = true;
                    return String::new();
                };
                let last_text = slice.get(ls..le).unwrap_or_default();
                // Step 3: try trimming one trailing incomplete token unless this is a
                // header-requires-children refusal.
                if !region.trimmed_token_once && !is_header_prunable_id(id) {
                    region.trimmed_token_once = true;
                    if let Some(shorter) = trim_last_token(last_text) {
                        let prefix = slice.get(..ls).unwrap_or_default();
                        let mut out =
                            String::with_capacity(prefix.len().saturating_add(shorter.len()));
                        out.push_str(prefix);
                        out.push_str(&shorter);
                        return out;
                    }
                }
                // Step 4: drop the refused trailing code line inside this region.
                region.trimmed_token_once = false;
                return trim_trailing_newline_before(slice, ls);
            }

            // No syntax refusal in this region: check for a dangling childless header
            // (`if`, `keep if`, `else`, bare `=`) at the end of the region.
            if let Some((ls, le, _)) = last_code_line_in_middle(slice, r_start_line) {
                let last_text = slice.get(ls..le).unwrap_or_default();
                if is_dangling_tail_header(last_text, after_region) {
                    any_changed = true;
                    region.tail_len = 0;
                    region.trimmed_token_once = false;
                    return trim_trailing_newline_before(slice, ls);
                }
            }

            region.done = true;
            slice.to_owned()
        }) else {
            return EditCompletion::Unmatched;
        };

        working = next_working;
        if !any_changed {
            break;
        }
    }

    // Universal readability invariant: if `contents` itself read cleanly and our
    // speculative splice + repair still left ANY refusal or unbalanced bracket
    // anywhere in the file (e.g. removing a parent `column` above indented children
    // or pruning a value beneath `state number =`), fall back to the valid `contents`
    // rather than returning a broken preview.
    if (scan_lex(contents).open_brackets.is_empty() && !scan_lex(&working).open_brackets.is_empty())
        || (before_refusals_empty && !refusal_spans(&working).is_empty())
    {
        return EditCompletion::Completed(contents.to_owned());
    }

    EditCompletion::Completed(working)
}

/// Checks whether splicing `cut_ranges` left an enclosing bracket opened BEFORE
/// a cut unbalanced when `contents` itself had balanced brackets.
fn has_newly_unclosed_enclosing_bracket(
    contents: &str,
    spliced: &str,
    cut_ranges: &[(usize, usize)],
) -> bool {
    if !scan_lex(contents).open_brackets.is_empty() {
        return false;
    }
    let after_scan = scan_lex(spliced);
    if after_scan.open_brackets.is_empty() {
        return false;
    }
    cut_ranges.iter().any(|&(cut_start, _)| {
        after_scan
            .open_brackets
            .iter()
            .any(|&(_, opener_byte, _)| opener_byte < cut_start)
    })
}

/// When `contents` was bracket-balanced and a streaming replacement deleted a
/// closing `]` or `)` belonging to an enclosing multi-line construct opened before
/// a cut, synthesizes the missing closer(s) at the cut boundary so the surrounding
/// construct stays intact while streaming.
fn try_close_enclosing_brackets(
    contents: &str,
    spliced: &str,
    cut_ranges: &[(usize, usize)],
    old_ends_with_newline: bool,
) -> Option<String> {
    if !scan_lex(contents).open_brackets.is_empty() {
        return None;
    }
    let after_scan = scan_lex(spliced);
    if after_scan.open_brackets.is_empty() {
        return None;
    }
    if cut_ranges.len() != 1 {
        return None;
    }
    let &(cut_start, cut_end) = cut_ranges.first()?;
    let enclosing_openers: Vec<char> = after_scan
        .open_brackets
        .iter()
        .filter(|&&(_, opener_byte, _)| opener_byte < cut_start)
        .map(|&(_, _, ch)| ch)
        .collect();
    if enclosing_openers.is_empty() {
        return None;
    }
    let eff_end = cut_effective_end(spliced, cut_start, cut_end, old_ends_with_newline);
    let prefix = spliced.get(..eff_end)?;
    let suffix = spliced.get(eff_end..)?;
    let mut out = String::with_capacity(spliced.len().saturating_add(enclosing_openers.len()));
    out.push_str(prefix);
    for &opener in enclosing_openers.iter().rev() {
        let closer = match opener {
            '[' => ']',
            '(' => ')',
            _ => continue,
        };
        out.push(closer);
    }
    out.push_str(suffix);
    Some(out)
}

/// Excises only the top-level whitespace-separated tokens on `line` (keeping
/// balanced `(...)` / `[...]` expressions and quotes whole) that overlap any
/// sorted `(cut_start, cut_end)` in `cuts`, in a single linear `O(T + C)` pass.
/// Zero-width cuts (`cut_start == cut_end`) match any token touching that boundary
/// (such as `width=` after replacing `12` with `""`).
fn excise_cut_tokens_on_line(line: &str, cuts: &[(usize, usize)]) -> String {
    let indent_len = line
        .len()
        .saturating_sub(line.trim_start_matches([' ', '\t']).len());
    let indent = line.get(..indent_len).unwrap_or_default();
    let body = line.get(indent_len..).unwrap_or_default();

    // Group `(...)`/`[...]` tokens ONLY when brackets on `line` are balanced; if a
    // streaming cut introduced unclosed openers (`width=( height=( opacity=1`),
    // split on whitespace outside quotes/templates so untouched trailing attributes
    // (`opacity=1`) are never swallowed into the broken token.
    let group_brackets = scan_lex(line).open_brackets.is_empty();
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut within = Within::Code;
    let mut escaped = false;
    let mut brackets: usize = 0;
    let mut token_start: Option<usize> = None;

    let mut chars = body.char_indices().peekable();
    while let Some((byte, c)) = chars.next() {
        let abs = indent_len.saturating_add(byte);
        if escaped {
            escaped = false;
            continue;
        }
        match within {
            Within::Code => {
                if (c == ' ' || c == '\t') && brackets == 0 {
                    if let Some(start) = token_start.take() {
                        tokens.push((start, abs));
                    }
                } else {
                    if token_start.is_none() {
                        token_start = Some(abs);
                    }
                    if c == words::QUOTE {
                        within = Within::Text;
                    } else if c == words::TEMPLATE {
                        within = Within::Template;
                    } else if group_brackets && words::OPENERS.contains(&c) {
                        brackets = brackets.saturating_add(1);
                    } else if group_brackets && words::CLOSERS.contains(&c) {
                        brackets = brackets.saturating_sub(1);
                    }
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
    if let Some(start) = token_start {
        tokens.push((start, line.len()));
    }

    // Both `tokens` and `cuts` are ascending; merge with one monotonic cursor.
    let mut kept_tokens: Vec<&str> = Vec::with_capacity(tokens.len());
    let mut cut_idx = 0usize;
    for (tok_start, tok_end) in tokens {
        // Advance past cuts strictly before `tok_start`.
        while let Some(&(c_start, c_end)) = cuts.get(cut_idx) {
            let strictly_before = if c_start == c_end {
                c_end < tok_start
            } else {
                c_end <= tok_start
            };
            if strictly_before {
                cut_idx = cut_idx.saturating_add(1);
            } else {
                break;
            }
        }
        let touches_cut = cuts.get(cut_idx).is_some_and(|&(c_start, c_end)| {
            if c_start == c_end {
                tok_start <= c_start && c_start <= tok_end
            } else {
                tok_start < c_end && c_start < tok_end
            }
        });
        if !touches_cut && let Some(tok) = line.get(tok_start..tok_end) {
            kept_tokens.push(tok);
        }
    }

    if kept_tokens.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(line.len());
    out.push_str(indent);
    for (i, tok) in kept_tokens.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(tok);
    }
    out
}

/// Rebuilds `working` in a single forward pass across strictly disjoint `regions`,
/// updating each region's `(start, end)` offsets in place and enforcing
/// [`MAX_SOURCE_BYTES`] on the combined output. Consumes a trailing line break ONLY
/// when a previously non-empty region shrinks to empty.
fn rebuild_with_regions(
    working: &str,
    regions: &mut [RepairRegion],
    mut transform: impl FnMut(&mut RepairRegion, &str) -> String,
) -> Option<String> {
    let mut out = String::with_capacity(working.len().min(MAX_SOURCE_BYTES));
    let mut cursor = 0usize;

    for idx in 0..regions.len() {
        let next_start = regions
            .get(idx.saturating_add(1))
            .map_or(working.len(), |r| r.start);
        let Some(region) = regions.get_mut(idx) else {
            break;
        };
        let start = region.start.max(cursor);
        let end = region.end.max(start).min(working.len());
        let unchanged = working.get(cursor..start).unwrap_or_default();
        if out.len().checked_add(unchanged.len())? > MAX_SOURCE_BYTES {
            return None;
        }
        out.push_str(unchanged);

        let slice = working.get(start..end).unwrap_or_default();
        let replaced = transform(region, slice);
        if out.len().checked_add(replaced.len())? > MAX_SOURCE_BYTES {
            return None;
        }
        let new_start = out.len();
        out.push_str(&replaced);
        let new_end = out.len();

        region.start = new_start;
        region.end = new_end;
        cursor = end;

        if !slice.is_empty() && replaced.is_empty() && cursor < next_start {
            let rem = working.get(cursor..next_start).unwrap_or_default();
            if rem.starts_with("\r\n") {
                cursor = cursor.saturating_add(2);
            } else if rem.starts_with('\n') {
                cursor = cursor.saturating_add(1);
            }
        }
    }

    let trailing = working.get(cursor..).unwrap_or_default();
    if out.len().checked_add(trailing.len())? > MAX_SOURCE_BYTES {
        return None;
    }
    out.push_str(trailing);
    Some(out)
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
    /// Unclosed `(` or `[` stack storing `(line_start_byte, char_byte_offset, opener_char)`.
    open_brackets: Vec<(usize, usize, char)>,
}

fn scan_lex(source: &str) -> LexScan {
    let mut within = Within::Code;
    let mut escaped = false;
    let mut open_quote_byte: Option<usize> = None;
    let mut open_template_byte: Option<usize> = None;
    let mut open_brackets: Vec<(usize, usize, char)> = Vec::new();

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
                open_brackets.push((line_start, byte, c));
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

    if let Some(&(opener_line_start, _, _)) = scan.open_brackets.first()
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
                trim_token_containing(last_line_no_cr, local_quote)
            } else {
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
            if let Some(&(_, bracket_byte, _)) = scan.open_brackets.first() {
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

        let refusal_on_last = parsed
            .refusals
            .iter()
            .find(|r| r.at.start.line <= last_line_num && r.at.end.line >= last_line_num);

        let Some(refusal) = refusal_on_last else {
            return;
        };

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

/// Returns `true` when `line` is a dangling childless conditional (`if ...`,
/// `keep if ...`, `else`, `else if ...`) or ends with a bare `=` outside quotes
/// and `after_line` does not supply indented children.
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
    if trimmed == words::ELSE
        || trimmed.starts_with("else ")
        || trimmed.starts_with("else\t")
        || trimmed == words::IF
        || trimmed.starts_with("if ")
        || trimmed.starts_with("if\t")
        || trimmed == "keep if"
        || trimmed.starts_with("keep if ")
        || trimmed.starts_with("keep if\t")
    {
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
        let content = piece.strip_suffix('\n').unwrap_or(piece);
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

fn count_newlines(text: &str) -> u32 {
    let count = text.bytes().filter(|&b| b == b'\n').count();
    u32::try_from(count).unwrap_or(u32::MAX)
}
