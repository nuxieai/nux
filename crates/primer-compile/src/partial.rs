//! Suffix-preserving partial completion for streamed `.pr` file writes and edits.
//!
//! Pure and panic-free: operates solely on UTF-8 source slices and [`crate::read::read`],
//! repairing incomplete trailing lines, open `text "..."` literals, unfinished
//! attributes/templates/bracket continuations, and dangling block headers while keeping
//! untouched suffixes intact. All replacement expansion is bounded by
//! [`crate::limits::MAX_SOURCE_BYTES`], and batched repair across `replaceAll` matches
//! runs in a bounded number of whole-file reads (`O(file_bytes)`).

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
/// - Bounds every replacement's projected byte length against [`MAX_SOURCE_BYTES`]
///   before allocating.
/// - When `!complete`, tries the exact suffix-preserving multi-range splice first and
///   repairs refused regions in a single batched, bounded pass loop.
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
            return complete_partial_final_entry(
                &contents,
                &found,
                old.len(),
                old.ends_with('\n'),
                new,
            );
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
/// even across arbitrarily nested multi-line refusals in `O(log F)` amortized time.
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

/// Identifies indices in `cut_ranges` whose lines touch a refusal in `refusals`
/// or whose last line has a dangling childless header.
fn find_refused_cuts(
    spliced: &str,
    cut_ranges: &[(usize, usize)],
    refusals: &[(u32, u32, u32, &'static str)],
) -> Vec<usize> {
    let line_starts = line_start_offsets(spliced);
    cut_ranges
        .iter()
        .enumerate()
        .filter_map(|(idx, &(cut_start, cut_end))| {
            let effective_end = cut_effective_end(spliced, cut_start, cut_end);
            let start_line = line_number_at(&line_starts, cut_start);
            let end_line = line_number_at(&line_starts, effective_end);
            let cut_slice = spliced.get(cut_start..effective_end).unwrap_or_default();
            let next_line = if has_unclosed_lexical_state(cut_slice) {
                end_line.saturating_add(1)
            } else {
                end_line
            };
            let refused = first_refusal_in_range(refusals, start_line, next_line).is_some();
            if refused {
                return Some(idx);
            }
            // Also detect dangling childless headers (`if`, `keep if`, `else`, bare `=`)
            // even when `read` itself did not emit a refusal.
            let line_start = spliced
                .get(..cut_start)
                .and_then(|p| p.rfind('\n').map(|pos| pos.saturating_add(1)))
                .unwrap_or(0);
            let after_end = spliced.get(effective_end..).unwrap_or_default();
            let line_end_after = spliced
                .get(effective_end..)
                .and_then(|s| s.find('\n').map(|pos| effective_end.saturating_add(pos)))
                .unwrap_or(spliced.len());
            let region = spliced.get(line_start..effective_end).unwrap_or_default();
            let same_line_tail = spliced.get(effective_end..line_end_after).unwrap_or_default();
            if same_line_tail.trim().is_empty()
                && let Some((ls, le, _)) = last_code_line_in_middle(region, 1)
                && let Some(last_line) = region.get(ls..le)
                && is_dangling_tail_header(last_line, after_end)
            {
                return Some(idx);
            }
            None
        })
        .collect()
}

/// If a cut ends right after a `\n` (for example, after restoring a consumed
/// newline), returns the byte position before that terminating line break so
/// the next untouched sibling line is not included in the cut's line range.
fn cut_effective_end(spliced: &str, cut_start: usize, cut_end: usize) -> usize {
    if cut_end > cut_start && spliced.as_bytes().get(cut_end.saturating_sub(1)) == Some(&b'\n') {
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
    let count = text
        .bytes()
        .rev()
        .take_while(|&b| b == b'\\')
        .count();
    count % 2 == 1
}

/// One disjoint line-bounded repair region tracked across batched passes.
struct RepairRegion {
    start: usize,
    end: usize,
    /// Trailing untouched bytes on the final line of this region (after the cut).
    tail_len: usize,
    trimmed_token_once: bool,
    done: bool,
}

/// Splices the final streaming entry across all matched positions (`found`), trying
/// the exact suffix-preserving splice first, then boundary-restored / trailing-escape-stripped
/// variants, and finally repairing all remaining refused regions in batched disjoint
/// linear passes bounded to at most [`MAX_PRUNE_PASSES`] whole-file reads total.
fn complete_partial_final_entry(
    contents: &str,
    found: &[usize],
    old_len: usize,
    old_ends_with_newline: bool,
    partial_new: &str,
) -> EditCompletion {
    let Some((raw_spliced, raw_cuts)) = splice_all(contents, found, old_len, partial_new) else {
        return EditCompletion::Unmatched;
    };
    let raw_refusals = refusal_spans(&raw_spliced);
    let raw_bad = find_refused_cuts(&raw_spliced, &raw_cuts, &raw_refusals);
    if raw_bad.is_empty() {
        return EditCompletion::Completed(raw_spliced);
    }

    // Try restoring a consumed trailing newline (`old.ends_with('\n')`) and/or
    // stripping a trailing lone `\` escape against the existing inline suffix
    // before falling back to cut-line repair.
    let mut adjusted = partial_new.to_owned();
    let stripped_escape = if has_trailing_odd_backslashes(&adjusted) {
        adjusted.pop();
        true
    } else {
        false
    };
    let restored_newline = if old_ends_with_newline && !adjusted.ends_with('\n') {
        adjusted.push('\n');
        true
    } else {
        false
    };

    let (mut working, cut_ranges, bad_indices) = if stripped_escape || restored_newline {
        let Some((alt_spliced, alt_cuts)) = splice_all(contents, found, old_len, &adjusted) else {
            return EditCompletion::Unmatched;
        };
        let alt_refusals = refusal_spans(&alt_spliced);
        let alt_bad = find_refused_cuts(&alt_spliced, &alt_cuts, &alt_refusals);
        if alt_bad.is_empty() {
            return EditCompletion::Completed(alt_spliced);
        }
        if restored_newline || alt_bad.len() <= raw_bad.len() {
            (alt_spliced, alt_cuts, alt_bad)
        } else {
            (raw_spliced, raw_cuts, raw_bad)
        }
    } else {
        (raw_spliced, raw_cuts, raw_bad)
    };

    // Build strictly disjoint line-bounded regions from refused cuts so multiple
    // edits sharing one line merge cleanly and never corrupt sibling lines or offsets.
    let mut regions: Vec<RepairRegion> = Vec::with_capacity(bad_indices.len());
    for idx in bad_indices {
        let Some(&(cut_start, cut_end)) = cut_ranges.get(idx) else {
            continue;
        };
        let line_start = working
            .get(..cut_start)
            .and_then(|p| p.rfind('\n').map(|pos| pos.saturating_add(1)))
            .unwrap_or(0);
        let ends_at_nl = cut_end > cut_start
            && working.as_bytes().get(cut_end.saturating_sub(1)) == Some(&b'\n');
        let (line_end, tail_len) = if ends_at_nl {
            let eff = cut_effective_end(&working, cut_start, cut_end);
            (eff, 0usize)
        } else {
            let nl = working
                .get(cut_end..)
                .and_then(|s| s.find('\n').map(|pos| cut_end.saturating_add(pos)))
                .unwrap_or(working.len());
            let no_cr = if nl > cut_end && working.as_bytes().get(nl.saturating_sub(1)) == Some(&b'\r') {
                nl.saturating_sub(1)
            } else {
                nl
            };
            (no_cr, no_cr.saturating_sub(cut_end))
        };

        if let Some(prev) = regions.last_mut()
            && line_start <= prev.end
        {
            // Overlapping or same-line cuts merge into one whole-line region.
            prev.end = prev.end.max(line_end);
            prev.tail_len = 0;
        } else {
            regions.push(RepairRegion {
                start: line_start,
                end: line_end,
                tail_len,
                trimmed_token_once: false,
                done: false,
            });
        }
    }

    // Pass 0: batched lexical repair across all disjoint regions in ONE linear pass.
    working = rebuild_with_regions(&working, &mut regions, |region, slice| {
        if region.tail_len > 0 && region.tail_len <= slice.len() {
            let split = slice.len().saturating_sub(region.tail_len);
            let before_cut = slice.get(..split).unwrap_or_default();
            let tail = slice.get(split..).unwrap_or_default();
            let repaired_before = repair_eof_lexical(before_cut);
            let mut out = String::with_capacity(repaired_before.len().saturating_add(tail.len()));
            out.push_str(&repaired_before);
            out.push_str(tail);
            out
        } else {
            repair_eof_lexical(slice)
        }
    });

    // Bounded batched pruning loop: at most MAX_PRUNE_PASSES whole-file reads total.
    for _ in 0..MAX_PRUNE_PASSES {
        if regions.iter().all(|r| r.done) {
            break;
        }
        let refusals = refusal_spans(&working);
        let line_starts = line_start_offsets(&working);
        let mut any_changed = false;

        let next_working = rebuild_with_regions(&working, &mut regions, |region, slice| {
            if region.done {
                return slice.to_owned();
            }
            if slice.is_empty() {
                region.done = true;
                return String::new();
            }
            let r_start_line = line_number_at(&line_starts, region.start);
            let r_end_line = line_number_at(&line_starts, region.end);
            let refusal_id = first_refusal_in_range(&refusals, r_start_line, r_end_line);
            let after_region = working.get(region.end..).unwrap_or_default();

            if let Some(id) = refusal_id {
                any_changed = true;
                // Step 1: if an untouched inline tail was kept and still causes a
                // refusal, drop only that broken same-line tail while preserving all
                // subsequent lines (`after_region`).
                if region.tail_len > 0 && region.tail_len <= slice.len() {
                    let split = slice.len().saturating_sub(region.tail_len);
                    let before_cut = slice.get(..split).unwrap_or_default();
                    region.tail_len = 0;
                    region.trimmed_token_once = false;
                    return repair_eof_lexical(before_cut);
                }
                let Some((ls, le, _)) = last_code_line_in_middle(slice, r_start_line) else {
                    region.done = true;
                    return String::new();
                };
                let last_text = slice.get(ls..le).unwrap_or_default();
                // Step 2: try trimming one trailing incomplete token unless this is a
                // header-requires-children refusal.
                if !region.trimmed_token_once && !is_header_prunable_id(id) {
                    region.trimmed_token_once = true;
                    if let Some(shorter) = trim_last_token(last_text) {
                        let prefix = slice.get(..ls).unwrap_or_default();
                        let mut out = String::with_capacity(prefix.len().saturating_add(shorter.len()));
                        out.push_str(prefix);
                        out.push_str(&shorter);
                        return out;
                    }
                }
                // Step 3: drop the refused trailing code line inside this region.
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
        });

        working = next_working;
        if !any_changed {
            break;
        }
    }

    EditCompletion::Completed(working)
}

/// Rebuilds `working` in a single forward pass across strictly disjoint `regions`,
/// updating each region's `(start, end)` offsets in place. When a region shrinks to
/// empty right before a line break that sits outside the next region, consumes that
/// single line break so dropping a whole broken line leaves no spurious blank line.
fn rebuild_with_regions(
    working: &str,
    regions: &mut [RepairRegion],
    mut transform: impl FnMut(&mut RepairRegion, &str) -> String,
) -> String {
    let mut out = String::with_capacity(working.len());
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
        out.push_str(working.get(cursor..start).unwrap_or_default());

        let slice = working.get(start..end).unwrap_or_default();
        let replaced = transform(region, slice);
        let new_start = out.len();
        out.push_str(&replaced);
        let new_end = out.len();

        region.start = new_start;
        region.end = new_end;
        cursor = end;

        if replaced.is_empty() && cursor < next_start {
            let rem = working.get(cursor..next_start).unwrap_or_default();
            if rem.starts_with("\r\n") {
                cursor = cursor.saturating_add(2);
            } else if rem.starts_with('\n') {
                cursor = cursor.saturating_add(1);
            }
        }
    }

    out.push_str(working.get(cursor..).unwrap_or_default());
    out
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
