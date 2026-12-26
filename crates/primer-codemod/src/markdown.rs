//! Extractor and lossless rewriter for fenced ```` ```primer ```` code blocks
//! inside Markdown documentation and Agent Skill files.
//!
//! Tracks *all* enclosing Markdown code fences (both backtick and tilde fences)
//! regardless of language so nested ```` ```primer ```` examples inside an outer
//! ````` ````markdown ````` fence are never misidentified as live Primer blocks.
//! By default, fences annotated with `refused=...` (intentional negative
//! compiler-refusal examples in Primer reference docs) are skipped so codemods
//! never accidentally "fix" deliberate error illustrations.

/// Options governing which Markdown fences are eligible for codemodding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkdownOptions {
    /// When `true`, also transform fences tagged with `refused=...`.
    pub include_refused: bool,
}

/// One extracted fenced Primer code block inside a Markdown document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownBlock {
    /// 1-based line number of the first line *inside* the fence.
    pub start_line: u32,
    /// Exact byte offset in the Markdown source where the block body begins.
    pub content_start: usize,
    /// Exact byte offset in the Markdown source where the block body ends
    /// (just before the closing fence line).
    pub content_end: usize,
    /// Info string after the opening backticks (e.g. `"primer"` or
    /// `"primer refused=type.mismatch"`).
    pub info: String,
    /// Leading indentation of the opening fence (re-applied to rewritten lines).
    pub indent: String,
    /// Dedented Primer source text inside the fence.
    pub source: String,
}

/// Extracts every eligible top-level fenced ```` ```primer ```` block in
/// `markdown`.
pub fn extract_primer_blocks(markdown: &str, options: MarkdownOptions) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let mut offset = 0usize;
    let mut line_no: u32 = 1;

    let mut open: Option<OpenFence> = None;

    for raw_line in markdown.split_inclusive('\n') {
        let line_start = offset;
        offset = offset.saturating_add(raw_line.len());
        let stripped = raw_line.strip_suffix('\n').unwrap_or(raw_line);
        let stripped = stripped.strip_suffix('\r').unwrap_or(stripped);

        if let Some(active) = &open {
            if is_closing_fence(stripped, active.fence_char, active.fence_count, active.indent.len()) {
                if active.eligible {
                    let raw_body = markdown
                        .get(active.content_start..line_start)
                        .unwrap_or_default();
                    let dedented = dedent_body(raw_body, &active.indent);
                    blocks.push(MarkdownBlock {
                        start_line: active.start_line,
                        content_start: active.content_start,
                        content_end: line_start,
                        info: active.info.clone(),
                        indent: active.indent.clone(),
                        source: dedented,
                    });
                }
                open = None;
            }
        } else if let Some((indent, fence_char, fence_count, info, in_blockquote)) =
            parse_opening_fence(stripped)
        {
            let eligible =
                !in_blockquote && fence_char == b'`' && is_eligible_primer_info(info, options);
            open = Some(OpenFence {
                start_line: line_no.saturating_add(1),
                content_start: offset,
                fence_char,
                fence_count,
                indent,
                info: info.to_owned(),
                eligible,
            });
        }

        line_no = line_no.saturating_add(1);
    }

    blocks
}

/// Replaces transformed Markdown blocks back into `markdown` losslessly.
/// `replacements` must be `(block_index, new_dedented_source)` pairs in any order.
pub fn rewrite_markdown_blocks(
    markdown: &str,
    blocks: &[MarkdownBlock],
    replacements: &[(usize, String)],
) -> String {
    if replacements.is_empty() {
        return markdown.to_owned();
    }
    let mut sorted: Vec<(usize, &str)> = replacements
        .iter()
        .map(|(idx, text)| (*idx, text.as_str()))
        .collect();
    sorted.sort_by_key(|(idx, _)| *idx);

    let mut out = String::with_capacity(markdown.len());
    let mut cursor = 0usize;
    for (idx, new_source) in sorted {
        let Some(block) = blocks.get(idx) else {
            continue;
        };
        if block.content_start < cursor || block.content_end < block.content_start {
            continue;
        }
        if let Some(prefix) = markdown.get(cursor..block.content_start) {
            out.push_str(prefix);
        }
        let reindented = reindent_body(new_source, &block.indent);
        out.push_str(&reindented);
        if !reindented.is_empty() && !reindented.ends_with('\n') {
            out.push('\n');
        }
        cursor = block.content_end;
    }
    if let Some(tail) = markdown.get(cursor..) {
        out.push_str(tail);
    }
    out
}

struct OpenFence {
    start_line: u32,
    content_start: usize,
    fence_char: u8,
    fence_count: usize,
    indent: String,
    info: String,
    eligible: bool,
}

fn parse_opening_fence(line: &str) -> Option<(String, u8, usize, &str, bool)> {
    let (container_indent, rest, in_blockquote) = strip_container_prefix(line);
    let trimmed_start = rest.trim_start_matches(' ');
    let extra_spaces = rest.len().saturating_sub(trimmed_start.len());
    // CommonMark fenced code blocks allow at most 3 spaces of indentation
    // beyond the enclosing list/blockquote container.
    if extra_spaces > 3 {
        return None;
    }
    let first = *trimmed_start.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let fence_count = trimmed_start.bytes().take_while(|&b| b == first).count();
    if fence_count < 3 {
        return None;
    }
    let info = trimmed_start.get(fence_count..)?.trim();
    if first == b'`' && info.contains('`') {
        return None;
    }
    let total_indent = " ".repeat(container_indent.saturating_add(extra_spaces));
    Some((total_indent, first, fence_count, info, in_blockquote))
}

fn is_closing_fence(line: &str, fence_char: u8, min_count: usize, container_indent: usize) -> bool {
    let (prefix_indent, rest, _) = strip_blockquote_prefix(line);
    let trimmed = rest.trim_start_matches(' ');
    let leading_spaces = prefix_indent.saturating_add(rest.len().saturating_sub(trimmed.len()));
    // Reject over-indented literal fence examples (CommonMark allows at most
    // 3 spaces past the opening fence's container indent).
    if leading_spaces > container_indent.saturating_add(3) {
        return false;
    }
    let count = trimmed.bytes().take_while(|&b| b == fence_char).count();
    if count < min_count {
        return false;
    }
    trimmed
        .get(count..)
        .is_some_and(|tail| tail.trim().is_empty())
}

/// Strips optional leading blockquote (`> `) and list markers (`- `, `* `,
/// `+ `, `1. `, `1) `) from `line`, returning `(content_indent_columns, rest,
/// saw_blockquote)`.
fn strip_container_prefix(line: &str) -> (usize, &str, bool) {
    let mut rest = line;
    let mut indent = 0usize;
    let mut saw_blockquote = false;

    loop {
        let trimmed = rest.trim_start_matches(' ');
        let spaces = rest.len().saturating_sub(trimmed.len());
        if let Some(after_gt) = trimmed.strip_prefix('>') {
            saw_blockquote = true;
            indent = indent.saturating_add(spaces).saturating_add(1);
            if let Some(after_sp) = after_gt.strip_prefix(' ') {
                indent = indent.saturating_add(1);
                rest = after_sp;
            } else {
                rest = after_gt;
            }
            continue;
        }
        // Unordered list marker: `- `, `* `, `+ `
        if let Some(after_bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            indent = indent.saturating_add(spaces).saturating_add(2);
            rest = after_bullet;
            continue;
        }
        // Ordered list marker: `<digits>. ` or `<digits>) `
        let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(after_digits) = trimmed.get(digits..)
            && let Some(after_marker) = after_digits
                .strip_prefix(". ")
                .or_else(|| after_digits.strip_prefix(") "))
        {
            indent = indent
                .saturating_add(spaces)
                .saturating_add(digits)
                .saturating_add(2);
            rest = after_marker;
            continue;
        }
        break;
    }

    (indent, rest, saw_blockquote)
}

fn strip_blockquote_prefix(line: &str) -> (usize, &str, bool) {
    let mut rest = line;
    let mut indent = 0usize;
    let mut saw_blockquote = false;
    loop {
        let trimmed = rest.trim_start_matches(' ');
        let spaces = rest.len().saturating_sub(trimmed.len());
        if let Some(after_gt) = trimmed.strip_prefix('>') {
            saw_blockquote = true;
            indent = indent.saturating_add(spaces).saturating_add(1);
            if let Some(after_sp) = after_gt.strip_prefix(' ') {
                indent = indent.saturating_add(1);
                rest = after_sp;
            } else {
                rest = after_gt;
            }
        } else {
            break;
        }
    }
    (indent, rest, saw_blockquote)
}

fn is_eligible_primer_info(info: &str, options: MarkdownOptions) -> bool {
    let mut parts = info.split_whitespace();
    let Some(lang) = parts.next() else {
        return false;
    };
    if lang != "primer" {
        return false;
    }
    if options.include_refused {
        return true;
    }
    !parts.any(|token| token.starts_with("refused="))
}

fn dedent_body(body: &str, indent: &str) -> String {
    if indent.is_empty() {
        return body.to_owned();
    }
    let mut out = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        if let Some(stripped) = line.strip_prefix(indent) {
            out.push_str(stripped);
        } else {
            out.push_str(line);
        }
    }
    out
}

fn reindent_body(body: &str, indent: &str) -> String {
    if indent.is_empty() {
        return body.to_owned();
    }
    let mut out = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        if line == "\n" || line == "\r\n" {
            out.push_str(line);
        } else {
            out.push_str(indent);
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn extracts_primer_blocks_and_skips_refused_examples_by_default() {
        let md = "\
# Doc

```primer
-- old comment
component A
  view
    text \"ok\"
```

```primer refused=type.mismatch
-- deliberately invalid
```

```rust
let x = 1;
```
";
        let blocks = extract_primer_blocks(md, MarkdownOptions::default());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].start_line, 4);
        assert!(blocks[0].source.starts_with("-- old comment\n"));

        let all = extract_primer_blocks(md, MarkdownOptions { include_refused: true });
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn ignores_primer_fences_nested_inside_outer_non_primer_fence() {
        let md = "\
# Meta doc

````markdown
Write a Primer snippet like this:

```primer
-- literal doc example, must not be rewritten
```
````

```primer
-- real block
```
";
        let blocks = extract_primer_blocks(md, MarkdownOptions::default());
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].source.contains("-- real block"));
    }

    #[test]
    fn rejects_over_indented_closing_fences_inside_outer_fence() {
        let md = "\
~~~markdown
Indented literal tilde example must NOT close outer fence:
    ~~~

```primer
-- literal inside tilde markdown fence
```
~~~

```primer
-- real block after tilde fence
```
";
        let blocks = extract_primer_blocks(md, MarkdownOptions::default());
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].source.contains("-- real block after tilde fence"));
    }

    #[test]
    fn tracks_fences_opened_directly_after_list_markers() {
        let md = "\
- ```rust
  let x = 1;
  ```

```primer
-- real block after list
```
";
        let blocks = extract_primer_blocks(md, MarkdownOptions::default());
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].source.contains("-- real block after list"));
    }

    #[test]
    fn rewrites_indented_blocks_losslessly() {
        let md = "- Example:\n\n  ```primer\n  -- hi\n  component A\n    view\n      text \"x\"\n  ```\n";
        let blocks = extract_primer_blocks(md, MarkdownOptions::default());
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].indent, "  ");
        let replaced = blocks[0].source.replace("-- hi", "// hi");
        let updated = rewrite_markdown_blocks(md, &blocks, &[(0, replaced)]);
        assert_eq!(
            updated,
            "- Example:\n\n  ```primer\n  // hi\n  component A\n    view\n      text \"x\"\n  ```\n"
        );
    }
}
