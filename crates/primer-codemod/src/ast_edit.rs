//! Reusable Primer AST and line-level edit builders for writing codemods.
//!
//! These helpers construct exact [`FileEdit`] spans against a `.pr` file and
//! its [`Parsed`] AST while preserving comments, blank lines, `export use`,
//! `as` aliases, and `\r\n` vs `\n` line endings.

use primer_compile::syntax::{Parsed, Pos, Span, Use, UseName};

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

/// Returns a [`Span`] covering the entire 1-based `line`, including its
/// trailing line break when another line follows (so replacing with `""`
/// cleanly deletes the whole line without leaving an orphan blank line).
pub fn whole_line_span(source: &str, line: u32) -> Option<Span> {
    let len = line_char_len(source, line)?;
    let next_line = line.saturating_add(1);
    if line_text(source, next_line).is_some() {
        Some(Span::new(Pos::new(line, 1), Pos::new(next_line, 1)))
    } else if line > 1 {
        let prev_line = line.saturating_sub(1);
        let prev_len = line_char_len(source, prev_line)?;
        Some(Span::new(
            Pos::new(prev_line, prev_len.saturating_add(1)),
            Pos::new(line, len.saturating_add(1)),
        ))
    } else {
        Some(Span::new(Pos::new(line, 1), Pos::new(line, len.saturating_add(1))))
    }
}

/// Builds a [`FileEdit`] deleting 1-based `line` completely.
pub fn delete_line(source: &str, line: u32) -> Option<FileEdit> {
    whole_line_span(source, line).map(|span| FileEdit::new(span, ""))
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

/// Formats a full `use` (or `export use`) statement.
pub fn format_use_line(exported: bool, names: &[String], from: &str) -> String {
    let prefix = if exported { "export use " } else { "use " };
    format!("{prefix}{} from \"{from}\"", names.join(", "))
}

/// Builds a [`FileEdit`] ensuring `symbol` is imported from `module` in `parsed`.
///
/// - Returns `None` if `symbol` is already imported from `module` (even under an
///   existing `export use` or alias, or bound locally).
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
    // Already imported from this module?
    for used in &parsed.file.uses {
        if used.from.text == module
            && used.names.iter().any(|n| n.name.text == symbol)
        {
            return None;
        }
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
        return Some(FileEdit::new(
            existing.span,
            format_use_line(false, &names, module),
        ));
    }

    let new_line = format!("use {symbol} from \"{module}\"");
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
        Some(FileEdit::new(
            target.span,
            format_use_line(target.exported, &remaining, module),
        ))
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
    fn add_use_is_noop_when_already_present() {
        let src = "use app from \"nux/app\"\n";
        let parsed = read(src);
        assert!(add_use_import(&parsed, src, "nux/app", "app").is_none());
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
