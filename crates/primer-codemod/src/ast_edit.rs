//! Reusable Primer AST and line-level edit builders for writing codemods.
//!
//! These helpers construct exact [`FileEdit`] spans against a `.pr` file and
//! its [`Parsed`] AST while preserving comments, blank lines, `export use`,
//! `as` aliases, escaped module paths, and `\r\n` vs `\n` line endings.

use primer_compile::quoted_text;
use primer_compile::syntax::{Declaration, Parsed, Pos, Span, Use, UseName};

use crate::patch::FileEdit;

/// Detects the dominant newline sequence in `source` (`"\r\n"` or `"\n"`).
pub fn line_ending(source: &str) -> &'static str {
    if source.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Returns the text of 1-based `line` without its trailing `\r` or `\n`.
pub fn line_text(source: &str, line: u32) -> Option<&str> {
    let idx = usize::try_from(line.checked_sub(1)?).ok()?;
    source.lines().nth(idx)
}

/// Returns the total number of non-empty-split lines in `source` (matching
/// `source.lines().count()`).
pub fn line_count(source: &str) -> u32 {
    u32::try_from(source.lines().count()).unwrap_or(u32::MAX)
}

/// Returns the character length (1-based column span) of 1-based `line`
/// without its trailing line break.
pub fn line_char_len(source: &str, line: u32) -> Option<u32> {
    let text = line_text(source, line)?;
    u32::try_from(text.chars().count()).ok()
}

/// Returns a [`Span`] covering the content of 1-based `line` (without its
/// trailing line break).
pub fn line_content_span(source: &str, line: u32) -> Option<Span> {
    let len = line_char_len(source, line)?;
    Some(Span::new(Pos::new(line, 1), Pos::new(line, len.saturating_add(1))))
}

/// Returns a [`Span`] covering the contiguous 1-based line range `start..=end`
/// (including line breaks so replacing with `""` removes the run cleanly
/// without leaving orphan blank lines).
pub fn whole_line_range_span(source: &str, start: u32, end: u32) -> Option<Span> {
    if start == 0 || start > end {
        return None;
    }
    let end_len = line_char_len(source, end)?;
    let next_line = end.saturating_add(1);
    if line_text(source, next_line).is_some() {
        // Another line follows: consume through column 1 of `next_line`.
        Some(Span::new(Pos::new(start, 1), Pos::new(next_line, 1)))
    } else if start > 1 {
        // Run reaches EOF: consume the newline at the end of `start - 1` through
        // the end of `end` (leaving any trailing EOF newline intact if present).
        let prev_line = start.saturating_sub(1);
        let prev_len = line_char_len(source, prev_line)?;
        Some(Span::new(
            Pos::new(prev_line, prev_len.saturating_add(1)),
            Pos::new(end, end_len.saturating_add(1)),
        ))
    } else if source.ends_with('\n') {
        // Covers the entire file including its trailing line break.
        Some(Span::new(Pos::new(1, 1), Pos::new(end.saturating_add(1), 1)))
    } else {
        // Covers the entire file from line 1 to the last line (no trailing newline).
        Some(Span::new(Pos::new(1, 1), Pos::new(end, end_len.saturating_add(1))))
    }
}

/// Returns a [`Span`] covering the entire 1-based `line`, including its
/// line break so replacing with `""` deletes the line cleanly.
pub fn whole_line_span(source: &str, line: u32) -> Option<Span> {
    whole_line_range_span(source, line, line)
}

/// Builds a [`FileEdit`] deleting 1-based `line` completely.
pub fn delete_line(source: &str, line: u32) -> Option<FileEdit> {
    whole_line_span(source, line).map(|span| FileEdit::new(span, ""))
}

/// Builds disjoint [`FileEdit`]s deleting every 1-based line in `lines`,
/// coalescing contiguous line runs so adjacent deletions (including consecutive
/// lines at EOF) never overlap.
pub fn delete_lines(source: &str, lines: &[u32], label: Option<&str>) -> Vec<FileEdit> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<u32> = lines.iter().copied().filter(|&l| l > 0).collect();
    sorted.sort_unstable();
    sorted.dedup();

    let mut edits = Vec::new();
    let mut idx = 0usize;
    while let Some(&run_start) = sorted.get(idx) {
        let mut run_end = run_start;
        idx = idx.saturating_add(1);
        while let Some(&next) = sorted.get(idx) {
            if next == run_end.saturating_add(1) {
                run_end = next;
                idx = idx.saturating_add(1);
            } else {
                break;
            }
        }
        if let Some(span) = whole_line_range_span(source, run_start, run_end) {
            let mut edit = FileEdit::new(span, "");
            if let Some(lbl) = label {
                edit = edit.with_label(lbl);
            }
            edits.push(edit);
        }
    }
    edits
}

/// Builds a [`FileEdit`] appending `suffix` at the end of 1-based `line`
/// (before trailing whitespace/newline — trimmed right so trailing spaces
/// are not doubled).
pub fn append_to_line(source: &str, line: u32, suffix: impl Into<String>) -> Option<FileEdit> {
    let text = line_text(source, line)?;
    let trimmed_len = u32::try_from(text.trim_end().chars().count()).ok()?;
    let full_len = u32::try_from(text.chars().count()).ok()?;
    let start = Pos::new(line, trimmed_len.saturating_add(1));
    let end = Pos::new(line, full_len.saturating_add(1));
    Some(FileEdit::new(Span::new(start, end), suffix))
}

/// Builds a [`FileEdit`] inserting one or more indented lines immediately
/// beneath 1-based `after_line`.
pub fn insert_lines_after(
    source: &str,
    after_line: u32,
    indent_spaces: usize,
    lines: &[&str],
) -> Option<FileEdit> {
    if lines.is_empty() {
        return None;
    }
    let len = line_char_len(source, after_line)?;
    let nl = line_ending(source);
    let pad = " ".repeat(indent_spaces);
    let mut inserted = String::new();
    for line in lines {
        inserted.push_str(nl);
        if !line.is_empty() {
            inserted.push_str(&pad);
            inserted.push_str(line);
        }
    }
    let at = Pos::new(after_line, len.saturating_add(1));
    Some(FileEdit::new(Span::new(at, at), inserted))
}

/// Formats a single [`UseName`] (`name` or `name as alias`).
pub fn format_use_name(entry: &UseName) -> String {
    match &entry.alias {
        Some(alias) => format!("{} as {}", entry.name.text, alias.text),
        None => entry.name.text.clone(),
    }
}

/// Formats a full `use` (or `export use`) statement, safely escaping `from`
/// with [`primer_compile::quoted_text`]. Returns `None` if `from` contains a
/// NUL character.
pub fn format_use_line(exported: bool, names: &[String], from: &str) -> Option<String> {
    let quoted = quoted_text(from)?;
    let prefix = if exported { "export use " } else { "use " };
    Some(format!("{prefix}{} from {quoted}", names.join(", ")))
}

/// Returns whether `symbol` is already bound locally at top level in `parsed`
/// (via any `use` local binding or top-level declaration/router).
pub fn is_locally_bound(parsed: &Parsed, symbol: &str) -> bool {
    if parsed
        .file
        .uses
        .iter()
        .any(|used| used.names.iter().any(|n| n.local().text == symbol))
    {
        return true;
    }
    if parsed.file.tables.iter().any(|table| table.name.text == symbol) {
        return true;
    }
    parsed.file.declarations.iter().any(|decl| match decl {
        Declaration::Component(d) => d.name.text == symbol,
        Declaration::Shape(d) => d.name.text == symbol,
        Declaration::Enum(d) => d.name.text == symbol,
        Declaration::TypeAlias(d) => d.name.text == symbol,
        Declaration::Resource(d) => d.name.text == symbol,
        Declaration::Send(d) => d.name.text == symbol,
        Declaration::Function(d) => d.name.text == symbol,
        Declaration::Operation(d) => d.name.text == symbol,
        Declaration::Derive(d) => d.name.text == symbol,
        Declaration::Style(d) => d.name.text == symbol,
        Declaration::Event(d) => d.name.text == symbol,
        Declaration::Keyframes(d) => d.name.text == symbol,
        Declaration::Haptic(d) => d.name.text == symbol,
        Declaration::Tag(d) => d.name.text == symbol,
        Declaration::Theme(_) | Declaration::Font(_) => false,
    })
}

/// Builds a [`FileEdit`] ensuring `symbol` is imported from `module` in `parsed`.
///
/// - Returns `None` if `symbol` is already imported from `module`, or if
///   `symbol` is already bound locally by another import (`as <symbol>`) or
///   top-level declaration.
/// - If a non-exported `use ... from "<module>"` already exists, merges `symbol`
///   into it cleanly on that line.
/// - Otherwise inserts `use <symbol> from "<module>"` right after the existing
///   `use` block, or right after leading file header comments if no `use` exists.
pub fn add_use_import(
    parsed: &Parsed,
    source: &str,
    module: &str,
    symbol: &str,
) -> Option<FileEdit> {
    // Already imported from this module, or already bound locally?
    for used in &parsed.file.uses {
        if used.from.text == module
            && used.names.iter().any(|n| n.name.text == symbol)
        {
            return None;
        }
    }
    if is_locally_bound(parsed, symbol) {
        return None;
    }

    // Merge into an existing plain `use ... from "<module>"` statement.
    if let Some(existing) = parsed
        .file
        .uses
        .iter()
        .find(|u| !u.exported && u.from.text == module)
    {
        let mut names: Vec<String> = existing.names.iter().map(format_use_name).collect();
        names.push(symbol.to_owned());
        let formatted = format_use_line(false, &names, module)?;
        return Some(FileEdit::new(existing.span, formatted));
    }

    let new_line = format_use_line(false, &[symbol.to_owned()], module)?;
    let nl = line_ending(source);

    // Insert right after the last `use` statement.
    if let Some(last_use) = parsed.file.uses.last() {
        return insert_lines_after(source, last_use.span.end.line, 0, &[new_line.as_str()]);
    }

    // Otherwise insert after any leading `//` comment banner + blank lines,
    // or at line 1 column 1.
    let mut insert_line: u32 = 1;
    let mut saw_header_comment = false;
    for (idx, text) in source.lines().enumerate() {
        let trimmed = text.trim();
        let line_no = u32::try_from(idx).unwrap_or(u32::MAX).saturating_add(1);
        if trimmed.starts_with("//") {
            saw_header_comment = true;
            insert_line = line_no.saturating_add(1);
        } else if trimmed.is_empty() && saw_header_comment {
            insert_line = line_no.saturating_add(1);
        } else {
            break;
        }
    }

    if line_text(source, insert_line).is_some() {
        let at = Pos::new(insert_line, 1);
        let text = if source.trim().is_empty() {
            format!("{new_line}{nl}")
        } else {
            format!("{new_line}{nl}{nl}")
        };
        Some(FileEdit::new(Span::new(at, at), text))
    } else if insert_line > 1 {
        insert_lines_after(source, insert_line.saturating_sub(1), 0, &[new_line.as_str()])
    } else {
        let at = Pos::new(1, 1);
        Some(FileEdit::new(Span::new(at, at), format!("{new_line}{nl}")))
    }
}

/// Builds a [`FileEdit`] removing `symbol` from `use ... from "<module>"`.
/// Deletes the entire `use` line when `symbol` was its only imported name.
pub fn remove_use_import(
    parsed: &Parsed,
    source: &str,
    module: &str,
    symbol: &str,
) -> Option<FileEdit> {
    let target: &Use = parsed.file.uses.iter().find(|u| {
        u.from.text == module && u.names.iter().any(|n| n.name.text == symbol)
    })?;

    let remaining: Vec<String> = target
        .names
        .iter()
        .filter(|n| n.name.text != symbol)
        .map(format_use_name)
        .collect();

    if remaining.is_empty() {
        delete_line(source, target.span.start.line)
    } else {
        let formatted = format_use_line(target.exported, &remaining, module)?;
        Some(FileEdit::new(target.span, formatted))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use primer_compile::read;

    use super::*;
    use crate::patch::apply_edits;

    #[test]
    fn add_use_merges_into_existing_module_import() {
        let src = "use device from \"nux/app\"\n\ncomponent Main\n  view\n    text \"hi\"\n";
        let parsed = read(src);
        let edit = add_use_import(&parsed, src, "nux/app", "app").expect("edit");
        let out = apply_edits(src, &[edit]).expect("apply");
        assert_eq!(
            out.text,
            "use device, app from \"nux/app\"\n\ncomponent Main\n  view\n    text \"hi\"\n"
        );
    }

    #[test]
    fn add_use_inserts_after_header_comment_when_no_uses() {
        let src = "// File header\n\ncomponent Main\n  view\n    text \"hi\"\n";
        let parsed = read(src);
        let edit = add_use_import(&parsed, src, "nux/app", "app").expect("edit");
        let out = apply_edits(src, &[edit]).expect("apply");
        assert_eq!(
            out.text,
            "// File header\n\nuse app from \"nux/app\"\n\ncomponent Main\n  view\n    text \"hi\"\n"
        );
    }

    #[test]
    fn add_use_is_noop_when_already_present_or_locally_bound() {
        let src = "use app from \"nux/app\"\n";
        let parsed = read(src);
        assert!(add_use_import(&parsed, src, "nux/app", "app").is_none());

        let aliased = "use camera as device from \"other\"\n";
        let parsed_alias = read(aliased);
        assert!(add_use_import(&parsed_alias, aliased, "nux/app", "device").is_none());

        let declared = "derive app = true\n";
        let parsed_decl = read(declared);
        assert!(add_use_import(&parsed_decl, declared, "nux/app", "app").is_none());
    }

    #[test]
    fn format_use_line_escapes_special_module_paths() {
        let line = format_use_line(false, &["a".to_owned(), "b".to_owned()], "x\"y\\z").expect("escaped");
        assert_eq!(line, "use a, b from \"x\\\"y\\\\z\"");
    }

    #[test]
    fn delete_lines_coalesces_consecutive_eof_deletions_without_overlap() {
        let with_nl = "use a from \"m\"\nuse b from \"m\"\nuse c from \"m\"\n";
        let edits = delete_lines(with_nl, &[2, 3], None);
        assert_eq!(edits.len(), 1);
        let out = apply_edits(with_nl, &edits).expect("with nl");
        assert_eq!(out.text, "use a from \"m\"\n");

        let without_nl = "use a from \"m\"\nuse b from \"m\"\nuse c from \"m\"";
        let edits2 = delete_lines(without_nl, &[2, 3], None);
        assert_eq!(edits2.len(), 1);
        let out2 = apply_edits(without_nl, &edits2).expect("without nl");
        assert_eq!(out2.text, "use a from \"m\"");

        let all = "a\nb\n";
        let all_edits = delete_lines(all, &[1, 2], None);
        assert_eq!(apply_edits(all, &all_edits).expect("all").text, "");
    }

    #[test]
    fn remove_use_deletes_single_item_line_or_trims_list() {
        let single = "use app from \"nux/app\"\n\ncomponent Main\n  view\n    text \"hi\"\n";
        let parsed = read(single);
        let edit = remove_use_import(&parsed, single, "nux/app", "app").expect("edit");
        let out = apply_edits(single, &[edit]).expect("apply");
        assert_eq!(out.text, "\ncomponent Main\n  view\n    text \"hi\"\n");

        let multi = "use device, app from \"nux/app\"\n";
        let parsed_m = read(multi);
        let edit_m = remove_use_import(&parsed_m, multi, "nux/app", "app").expect("edit");
        let out_m = apply_edits(multi, &[edit_m]).expect("apply");
        assert_eq!(out_m.text, "use device from \"nux/app\"\n");
    }

    #[test]
    fn append_and_insert_indented_lines() {
        let src = "source diff(head: number): Summary\n";
        let edit = append_to_line(src, 1, "  needs drafts.read").expect("edit");
        let out = apply_edits(src, &[edit]).expect("apply");
        assert_eq!(out.text, "source diff(head: number): Summary  needs drafts.read\n");

        let block_src = "export operation run(): Out\n  let x = 1\n";
        let edit2 = insert_lines_after(block_src, 1, 2, &["needs", "  drafts.read", "  draft"])
            .expect("edit2");
        let out2 = apply_edits(block_src, &[edit2]).expect("apply2");
        assert_eq!(
            out2.text,
            "export operation run(): Out\n  needs\n    drafts.read\n    draft\n  let x = 1\n"
        );
    }
}
