//! Indentation- and bracket-continuation-aware line tree matching
//! `primer-compile/src/lines.rs`.

/// One logical item in an indentation block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockItem {
    Blank,
    Comment(String),
    Code(CodeLine),
}

/// One piece inside a logical code line (which may span multiple physical lines
/// when brackets `(`, `[`, `{` stay open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinePiece {
    Code {
        /// Original indentation in spaces (relative to column 0) of this
        /// physical line.
        indent: usize,
        /// Trimmed code text on this physical line.
        text: String,
    },
    /// A `//...` comment sitting inside a multi-line bracket continuation.
    InnerComment {
        indent: usize,
        text: String,
    },
}

/// A logical Primer line (possibly spanning multiple continuation lines) plus
/// its indented child block items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CodeLine {
    /// Original leading indentation in spaces (tabs expanded to 2 spaces).
    pub indent: usize,
    /// Physical lines making up this logical line.
    pub pieces: Vec<LinePiece>,
    /// Indented children beneath this line.
    pub children: Vec<BlockItem>,
}

impl CodeLine {
    /// Whether this logical line contains any `//` comments inside a bracket
    /// continuation.
    pub fn has_inner_comments(&self) -> bool {
        self.pieces
            .iter()
            .any(|p| matches!(p, LinePiece::InnerComment { .. }))
    }

    /// Concatenated raw code text across all `LinePiece::Code` segments,
    /// joined by single spaces (suitable for re-lexing when there are no
    /// inner comments).
    pub fn joined_code(&self) -> String {
        let mut out = String::new();
        for piece in &self.pieces {
            if let LinePiece::Code { text, .. } = piece {
                if !out.is_empty() && !text.is_empty() {
                    out.push(' ');
                }
                out.push_str(text);
            }
        }
        out
    }
}

#[derive(Debug)]
enum FlatItem {
    Blank,
    Comment { text: String },
    Code { indent: usize, line: CodeLine },
}

/// Parses `source` into a nested tree of [`BlockItem`]s preserving comments,
/// blank-line boundaries, and multi-line bracket continuations identically to
/// `primer-compile/src/lines.rs` (splitting LF and CRLF only, preserving
/// standalone `\r` inside literals and comments).
pub(crate) fn parse_tree(source: &str) -> Vec<BlockItem> {
    let normalized = source.replace("\r\n", "\n");
    let normalized = normalized.strip_suffix('\r').unwrap_or(&normalized);
    let raw: Vec<&str> = normalized.split('\n').collect();

    let mut flat: Vec<FlatItem> = Vec::new();
    let mut index = 0usize;

    while let Some(&raw_line) = raw.get(index) {
        let trimmed_end = raw_line.trim_end_matches([' ', '\t']);
        if trimmed_end.trim_matches([' ', '\t']).is_empty() {
            flat.push(FlatItem::Blank);
            index = index.saturating_add(1);
            continue;
        }
        let (indent, rest) = split_indent(trimmed_end);
        if rest.starts_with("//") {
            flat.push(FlatItem::Comment {
                text: rest.to_owned(),
            });
            index = index.saturating_add(1);
            continue;
        }

        let mut pieces = vec![LinePiece::Code {
            indent,
            text: rest.to_owned(),
        }];
        let mut open = BracketState::default();
        open.scan(rest);
        index = index.saturating_add(1);

        // Hold comments/blanks seen while a bracket is open until we know
        // whether another continuation line follows.
        let mut held_comments: Vec<(usize, String)> = Vec::new();
        while open.depth > 0 {
            let Some(&following) = raw.get(index) else {
                break;
            };
            let following_trimmed = following.trim_end_matches([' ', '\t']);
            if following_trimmed.trim_matches([' ', '\t']).is_empty() {
                // Blank line terminates bracket continuation in `lines.rs`.
                break;
            }
            let (inner_indent, inner_rest) = split_indent(following_trimmed);
            if inner_rest.starts_with("//") {
                held_comments.push((inner_indent, inner_rest.to_owned()));
                index = index.saturating_add(1);
                continue;
            }
            let closes = inner_rest.starts_with([')', ']', '}']);
            if inner_indent < indent || (inner_indent == indent && !closes) {
                break;
            }
            for (c_indent, c_text) in held_comments.drain(..) {
                pieces.push(LinePiece::InnerComment {
                    indent: c_indent,
                    text: c_text,
                });
            }
            pieces.push(LinePiece::Code {
                indent: inner_indent,
                text: inner_rest.to_owned(),
            });
            open.scan(inner_rest);
            index = index.saturating_add(1);
        }

        flat.push(FlatItem::Code {
            indent,
            line: CodeLine {
                indent,
                pieces,
                children: Vec::new(),
            },
        });
        // Any comments held after the last continuation line belong to the
        // following sibling, not inside the bracket continuation.
        for (_, c_text) in held_comments {
            flat.push(FlatItem::Comment { text: c_text });
        }
    }

    // Nest flat items into a tree by indentation level.
    // Comments and blanks sitting before a code line attach to the same block
    // as the following code line when that line is shallower/equal, or to the
    // current parent when trailing.
    let mut stack: Vec<(Option<usize>, Vec<BlockItem>)> = vec![(None, Vec::new())];
    let mut pending_trivia: Vec<FlatItem> = Vec::new();

    for item in flat {
        match item {
            FlatItem::Blank | FlatItem::Comment { .. } => {
                pending_trivia.push(item);
            }
            FlatItem::Code { indent, line } => {
                // Pop any open code frames whose indent >= this line's indent.
                while stack.len() > 1 {
                    let top_indent = stack.last().and_then(|(ind, _)| *ind);
                    if top_indent.is_some_and(|ti| ti >= indent) {
                        pop_frame(&mut stack);
                    } else {
                        break;
                    }
                }
                // Flush pending blanks/comments into the parent block that
                // owns this code line.
                if let Some((_, siblings)) = stack.last_mut() {
                    flush_trivia(&mut pending_trivia, siblings);
                }
                // Push this code line as the newest frame.
                if let Some((_, siblings)) = stack.last_mut() {
                    siblings.push(BlockItem::Code(line));
                }
                stack.push((Some(indent), Vec::new()));
            }
        }
    }

    // Trailing comments at EOF belong at the root (or flush after popping to
    // top-level). Pop all open frames first so trailing file comments sit at
    // root indent 0 rather than indented inside the last component.
    while stack.len() > 1 {
        pop_frame(&mut stack);
    }
    if let Some((_, root_items)) = stack.last_mut() {
        flush_trivia(&mut pending_trivia, root_items);
    }

    let mut root = stack
        .into_iter()
        .next()
        .map(|(_, items)| items)
        .unwrap_or_default();
    trim_and_collapse_blanks(&mut root);
    root
}

fn pop_frame(stack: &mut Vec<(Option<usize>, Vec<BlockItem>)>) {
    let Some((_, children)) = stack.pop() else {
        return;
    };
    if let Some((_, parent_items)) = stack.last_mut()
        && let Some(BlockItem::Code(last_code)) = parent_items.last_mut()
    {
        last_code.children = children;
    }
}

fn flush_trivia(pending: &mut Vec<FlatItem>, into: &mut Vec<BlockItem>) {
    for item in pending.drain(..) {
        match item {
            FlatItem::Blank => into.push(BlockItem::Blank),
            FlatItem::Comment { text, .. } => into.push(BlockItem::Comment(text)),
            FlatItem::Code { .. } => {}
        }
    }
}

/// Removes leading/trailing blank lines at the file level and collapses
/// consecutive blank lines to at most one recursively.
fn trim_and_collapse_blanks(items: &mut Vec<BlockItem>) {
    collapse_blanks_recursive(items, true);
}

fn collapse_blanks_recursive(items: &mut Vec<BlockItem>, is_root: bool) {
    let mut out: Vec<BlockItem> = Vec::with_capacity(items.len());
    let mut prev_blank = is_root;
    for mut item in items.drain(..) {
        match &mut item {
            BlockItem::Blank => {
                if !prev_blank {
                    out.push(BlockItem::Blank);
                    prev_blank = true;
                }
            }
            BlockItem::Comment(_) => {
                out.push(item);
                prev_blank = false;
            }
            BlockItem::Code(code) => {
                // Inside a block, drop leading blank lines right after a header
                // and trailing blank lines right before dedenting out.
                collapse_blanks_recursive(&mut code.children, true);
                out.push(item);
                prev_blank = false;
            }
        }
    }
    while matches!(out.last(), Some(BlockItem::Blank)) {
        out.pop();
    }
    *items = out;
}

/// Returns `(indent_in_spaces, rest_after_indent)` expanding each leading `\t`
/// to 2 spaces.
fn split_indent(line: &str) -> (usize, &str) {
    let mut spaces = 0usize;
    let mut byte_idx = 0usize;
    for (idx, ch) in line.char_indices() {
        match ch {
            ' ' => {
                spaces = spaces.saturating_add(1);
                byte_idx = idx.saturating_add(1);
            }
            '\t' => {
                spaces = spaces.saturating_add(2);
                byte_idx = idx.saturating_add(1);
            }
            _ => break,
        }
    }
    let rest = line.get(byte_idx..).unwrap_or_default();
    (spaces, rest)
}

#[derive(Default)]
enum Within {
    #[default]
    Code,
    Quote,
    Template,
    TemplateValue {
        braces: usize,
        in_quote: bool,
    },
}

/// Tracks open bracket depth `(`, `[`, `{` outside quotes/templates, mirroring
/// `primer-compile/src/lines.rs::Open`.
#[derive(Default)]
struct BracketState {
    depth: i64,
    within: Within,
}

impl BracketState {
    fn scan(&mut self, line: &str) {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        while let Some(&c) = chars.get(i) {
            match &mut self.within {
                Within::Code => match c {
                    '"' => self.within = Within::Quote,
                    '`' => self.within = Within::Template,
                    '(' | '[' | '{' => self.depth = self.depth.saturating_add(1),
                    ')' | ']' | '}' => self.depth = self.depth.saturating_sub(1),
                    '/' if chars.get(i.saturating_add(1)) == Some(&'/') => break,
                    _ => {}
                },
                Within::Quote => match c {
                    '\\' => {
                        i = i.saturating_add(1);
                    }
                    '"' => self.within = Within::Code,
                    _ => {}
                },
                Within::Template => match c {
                    '\\' => {
                        i = i.saturating_add(1);
                    }
                    '`' => self.within = Within::Code,
                    '$' if chars.get(i.saturating_add(1)) == Some(&'{') => {
                        i = i.saturating_add(1);
                        self.within = Within::TemplateValue {
                            braces: 1,
                            in_quote: false,
                        };
                    }
                    _ => {}
                },
                Within::TemplateValue { braces, in_quote } => {
                    if *in_quote {
                        match c {
                            '\\' => {
                                i = i.saturating_add(1);
                            }
                            '"' => *in_quote = false,
                            _ => {}
                        }
                    } else {
                        match c {
                            '"' => *in_quote = true,
                            '{' => *braces = braces.saturating_add(1),
                            '}' => {
                                *braces = braces.saturating_sub(1);
                                if *braces == 0 {
                                    self.within = Within::Template;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            i = i.saturating_add(1);
        }
        // Line break ends any unclosed string/template literal in `lines.rs`.
        self.within = Within::Code;
    }
}
