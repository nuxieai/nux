//! Extractor and lossless rewriter for fenced ```` ```primer ```` code blocks
//! inside Markdown documentation and Agent Skill files.
//!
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

/// Extracts every eligible fenced ```` ```primer ```` block in `markdown`.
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
            if is_closing_fence(stripped, active.tick_count) {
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
                open = None;
            }
        } else if let Some((indent, tick_count, info)) = parse_opening_fence(stripped)
            && is_eligible_primer_info(info, options)
        {
            open = Some(OpenFence {
                start_line: line_no.saturating_add(1),
                content_start: offset,
                tick_count,
                indent: indent.to_owned(),
                info: info.to_owned(),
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
    tick_count: usize,
    indent: String,
    info: String,
}

fn parse_opening_fence(line: &str) -> Option<(&str, usize, &str)> {
    let trimmed_start = line.trim_start_matches(' ');
    let indent_len = line.len().saturating_sub(trimmed_start.len());
    let indent = line.get(..indent_len)?;
    let tick_count = trimmed_start.bytes().take_while(|&b| b == b'`').count();
    if tick_count < 3 {
        return None;
    }
    let info = trimmed_start.get(tick_count..)?.trim();
    if info.contains('`') {
        return None;
    }
    Some((indent, tick_count, info))
}

fn is_closing_fence(line: &str, min_ticks: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    let tick_count = trimmed.bytes().take_while(|&b| b == b'`').count();
    if tick_count < min_ticks {
        return false;
    }
    trimmed
        .get(tick_count..)
        .is_some_and(|rest| rest.trim().is_empty())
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
