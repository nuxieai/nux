//! Canonical formatting engine for Primer line trees and token streams.

use crate::FormatOptions;
use crate::lex::{RawToken, TokKind, format_template_literal, tokenize};
use crate::tree::{BlockItem, CodeLine, LinePiece, parse_tree};

/// Block-level syntactic context inherited from enclosing headers so `=` and
/// `:` spacing is unambiguous across `style`, `theme`, `font`, `props`,
/// `shape`, `view`, `keyframes`, `action`/`fn`/`operation`, and `test`/`take`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockContext {
    Top,
    Theme,
    Style,
    Font,
    PropsOrShape,
    Component,
    CodeBlock,
    View,
    Keyframes,
    TestOrTake,
    Routes,
    Animator,
    Needs,
}

/// Formats a complete Primer document.
pub(crate) fn format_document(source: &str, options: FormatOptions) -> String {
    let items = parse_tree(source);
    if items.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(source.len().saturating_add(64));
    emit_block(&items, 0, BlockContext::Top, options, &mut out);
    // Guarantee single trailing newline for non-empty formatted output.
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Formats a single logical line snippet (without trailing newline) at
/// `indent_spaces` leading spaces.
pub(crate) fn format_single_snippet(
    line: &str,
    indent_spaces: usize,
    options: FormatOptions,
) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("//") {
        let mut out = String::new();
        push_spaces(&mut out, indent_spaces);
        out.push_str(trimmed);
        return out;
    }
    let ctx = infer_snippet_context(trimmed);
    let code_line = CodeLine {
        indent: indent_spaces,
        pieces: vec![LinePiece::Code {
            indent: indent_spaces,
            text: trimmed.to_owned(),
        }],
        children: Vec::new(),
    };
    let mut out = String::new();
    emit_code_line(&code_line, indent_spaces, ctx, options, &mut out);
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

fn infer_snippet_context(trimmed: &str) -> BlockContext {
    let first = first_word(trimmed);
    match first {
        "use" | "export" | "type" | "shape" | "enum" | "component" | "routes" | "event" | "source"
        | "send" | "fn" | "operation" | "theme" | "style" | "keyframes" | "font" | "test"
        | "take" | "preview" | "person" | "goal" | "tag" => BlockContext::Top,
        "mutation" | "state" | "derive" | "resource" | "action" | "task" | "on" | "props"
        | "slot" | "view" | "animator" => BlockContext::Component,
        "let" | "if" | "else" | "match" | "case" | "return" | "refresh" | "go" | "back"
        | "dismiss" | "exit" | "clear" | "haptic" => BlockContext::CodeBlock,
        "given" | "expect" | "tap" | "press" | "swipe" | "wait" | "focus" | "blur" | "slide"
        | "select" | "flick" | "scroll" | "drag" => BlockContext::TestOrTake,
        _ => BlockContext::CodeBlock,
    }
}

fn emit_block(
    items: &[BlockItem],
    indent_spaces: usize,
    ctx: BlockContext,
    options: FormatOptions,
    out: &mut String,
) {
    for item in items {
        match item {
            BlockItem::Blank => {
                out.push('\n');
            }
            BlockItem::Comment(comment) => {
                push_spaces(out, indent_spaces);
                out.push_str(comment);
                out.push('\n');
            }
            BlockItem::Code(code) => {
                emit_code_line(code, indent_spaces, ctx, options, out);
            }
        }
    }
}

fn emit_code_line(
    code: &CodeLine,
    indent_spaces: usize,
    ctx: BlockContext,
    options: FormatOptions,
    out: &mut String,
) {
    // 1. Check for collapsible block value `match` OR sole braced-match child
    //    beneath a whole-value `<lhs> =` header.
    if !code.has_inner_comments() {
        if let Some(collapsed) = try_collapse_option_match(code, indent_spaces, ctx, options) {
            push_spaces(out, indent_spaces);
            out.push_str(&collapsed);
            out.push('\n');
            return;
        }
        if let Some(normalized_lines) =
            try_normalize_child_braced_match(code, indent_spaces, ctx, options)
        {
            for line in normalized_lines {
                out.push_str(&line);
                out.push('\n');
            }
            return;
        }
    }

    // 2. Preserve multi-line bracket continuations that contain inner comments
    //    while normalizing token spacing and continuation indentation.
    if code.has_inner_comments() {
        emit_line_with_inner_comments(code, indent_spaces, ctx, out);
        let child_ctx = child_context_for(code, ctx);
        emit_block(
            &code.children,
            indent_spaces.saturating_add(2),
            child_ctx,
            options,
            out,
        );
        return;
    }

    let joined = code.joined_code();
    let Some(tokens) = tokenize(&joined) else {
        // Fallback on unlexable fragment: preserve trimmed text at canonical indent.
        push_spaces(out, indent_spaces);
        out.push_str(joined.trim());
        out.push('\n');
        let child_ctx = child_context_for(code, ctx);
        emit_block(
            &code.children,
            indent_spaces.saturating_add(2),
            child_ctx,
            options,
            out,
        );
        return;
    };

    // 3. Single-line `use` / `export use` invariant with canonically sorted
    //    imported names (never wrapped across lines).
    if ctx == BlockContext::Top
        && let Some(formatted_use) = try_format_use_line(&tokens)
    {
        push_spaces(out, indent_spaces);
        out.push_str(&formatted_use);
        out.push('\n');
        let child_ctx = child_context_for(code, ctx);
        emit_block(
            &code.children,
            indent_spaces.saturating_add(2),
            child_ctx,
            options,
            out,
        );
        return;
    }

    // 4. Whole-value inline braced `match` expansion (>2 arms or >max_width)
    //    for `derive x = match ...`, `let x = match ...`, `x = match ...`.
    if code.children.is_empty()
        && let Some(expanded_lines) = try_expand_inline_match(&tokens, indent_spaces, ctx, options)
    {
        for line in expanded_lines {
            out.push_str(&line);
            out.push('\n');
        }
        return;
    }

    // 5. Render canonical single-line form, wrapping long bracketed constructs
    //    (`(...)`, `[...]`) over `options.max_width` deterministically.
    let tokens = canonicalize_resource_retry_tokens(&tokens, ctx);
    let eq_mode = line_equals_mode(&tokens, ctx);
    let single = render_tokens(&tokens, eq_mode, ctx);

    if indent_spaces.saturating_add(single.chars().count()) <= options.max_width {
        push_spaces(out, indent_spaces);
        out.push_str(&single);
        out.push('\n');
    } else if let Some(wrapped) = try_wrap_line(&tokens, indent_spaces, eq_mode, ctx, options) {
        out.push_str(&wrapped);
        if !wrapped.ends_with('\n') {
            out.push('\n');
        }
    } else {
        push_spaces(out, indent_spaces);
        out.push_str(&single);
        out.push('\n');
    }

    let child_ctx = child_context_for(code, ctx);
    emit_block(
        &code.children,
        indent_spaces.saturating_add(2),
        child_ctx,
        options,
        out,
    );
}

fn emit_line_with_inner_comments(
    code: &CodeLine,
    base_indent: usize,
    ctx: BlockContext,
    out: &mut String,
) {
    let orig_base = code.indent;
    let (eq_mode, line_allows_needs_clause) = code
        .pieces
        .iter()
        .find_map(|p| match p {
            LinePiece::Code { text, .. } => tokenize(text).map(|t| {
                (
                    line_equals_mode(&t, ctx),
                    line_can_have_needs_clause(&t, ctx),
                )
            }),
            LinePiece::InnerComment { .. } => None,
        })
        .unwrap_or((EqualsMode::Attribute, false));

    let mut prev_code_indent = base_indent;
    let mut is_first_code = true;
    let mut pending_comments: Vec<String> = Vec::new();

    for piece in &code.pieces {
        match piece {
            LinePiece::InnerComment { text, .. } => {
                pending_comments.push(text.clone());
            }
            LinePiece::Code { indent, text } => {
                let target_indent = if is_first_code {
                    is_first_code = false;
                    base_indent
                } else {
                    let closes = text.starts_with([')', ']', '}']);
                    let rel = indent.saturating_sub(orig_base);
                    let even_rel = rel.saturating_add(1) / 2 * 2;
                    let desired = if closes && rel == 0 {
                        base_indent
                    } else if even_rel == 0 && !closes {
                        base_indent.saturating_add(2)
                    } else {
                        base_indent.saturating_add(even_rel)
                    };
                    // Strictly obey `primer-compile/src/lines.rs`: inner <= above + 2
                    desired.min(prev_code_indent.saturating_add(2))
                };

                let comment_indent = if text.starts_with([')', ']', '}']) {
                    prev_code_indent.max(base_indent.saturating_add(2))
                } else {
                    target_indent
                };
                for c in pending_comments.drain(..) {
                    push_spaces(out, comment_indent);
                    out.push_str(&c);
                    out.push('\n');
                }

                push_spaces(out, target_indent);
                if let Some(toks) = tokenize(text) {
                    let piece_mode = if target_indent == base_indent {
                        eq_mode
                    } else {
                        EqualsMode::Attribute
                    };
                    out.push_str(&render_tokens_inner(
                        &toks,
                        piece_mode,
                        ctx,
                        line_allows_needs_clause,
                    ));
                } else {
                    out.push_str(text.trim());
                }
                out.push('\n');
                prev_code_indent = target_indent;
            }
        }
    }
    for c in pending_comments {
        push_spaces(out, prev_code_indent);
        out.push_str(&c);
        out.push('\n');
    }
}

fn child_context_for(code: &CodeLine, parent_ctx: BlockContext) -> BlockContext {
    let joined = code.joined_code();
    let trimmed = joined.trim();
    let word = first_word(trimmed);
    let second = second_word(trimmed);

    let effective = if word == "export" { second } else { word };

    match parent_ctx {
        BlockContext::Top => match effective {
            "theme" => BlockContext::Theme,
            "style" => BlockContext::Style,
            "font" => BlockContext::Font,
            "shape" | "enum" => BlockContext::PropsOrShape,
            "component" => BlockContext::Component,
            "routes" => BlockContext::Routes,
            "keyframes" => BlockContext::Keyframes,
            "needs" => BlockContext::Needs,
            "fn" | "operation" => BlockContext::CodeBlock,
            "test" | "take" | "preview" | "person" => BlockContext::TestOrTake,
            _ => BlockContext::Top,
        },
        BlockContext::Component => match word {
            "props" => BlockContext::PropsOrShape,
            "view" => BlockContext::View,
            "animator" => BlockContext::Animator,
            "needs" => BlockContext::Needs,
            "action" | "on" | "task" | "derive" | "state" => BlockContext::CodeBlock,
            _ => BlockContext::CodeBlock,
        },
        BlockContext::Style => BlockContext::Style,
        BlockContext::Theme => BlockContext::Theme,
        BlockContext::Font => BlockContext::Font,
        BlockContext::PropsOrShape => BlockContext::PropsOrShape,
        BlockContext::View => BlockContext::View,
        BlockContext::Keyframes => BlockContext::Keyframes,
        BlockContext::TestOrTake => BlockContext::TestOrTake,
        BlockContext::Routes => BlockContext::Routes,
        BlockContext::Animator => BlockContext::Animator,
        BlockContext::Needs => BlockContext::Needs,
        BlockContext::CodeBlock => {
            if word == "needs" {
                BlockContext::Needs
            } else {
                BlockContext::CodeBlock
            }
        }
    }
}

/// Formats `[export] use a, b as c from "path"` onto one single line with
/// canonically sorted imports.
fn try_format_use_line(tokens: &[RawToken]) -> Option<String> {
    let mut i = 0usize;
    let exported = if tokens.get(i).is_some_and(|t| t.kind == TokKind::Name && t.text == "export") {
        i = i.saturating_add(1);
        true
    } else {
        false
    };
    if !tokens.get(i).is_some_and(|t| t.kind == TokKind::Name && t.text == "use") {
        return None;
    }
    i = i.saturating_add(1);

    let mut items: Vec<(String, Option<String>)> = Vec::new();
    loop {
        let name_tok = tokens.get(i)?;
        if name_tok.kind != TokKind::Name {
            return None;
        }
        let name = name_tok.text.clone();
        i = i.saturating_add(1);

        let alias = if tokens
            .get(i)
            .is_some_and(|t| t.kind == TokKind::Name && t.text == "as")
        {
            i = i.saturating_add(1);
            let alias_tok = tokens.get(i)?;
            if alias_tok.kind != TokKind::Name {
                return None;
            }
            i = i.saturating_add(1);
            Some(alias_tok.text.clone())
        } else {
            None
        };
        items.push((name, alias));

        if tokens
            .get(i)
            .is_some_and(|t| t.kind == TokKind::Mark && t.text == ",")
        {
            i = i.saturating_add(1);
            continue;
        }
        break;
    }

    if !tokens
        .get(i)
        .is_some_and(|t| t.kind == TokKind::Name && t.text == "from")
    {
        return None;
    }
    i = i.saturating_add(1);
    let path_tok = tokens.get(i)?;
    if path_tok.kind != TokKind::String {
        return None;
    }
    i = i.saturating_add(1);
    if i != tokens.len() {
        return None;
    }

    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = String::new();
    if exported {
        out.push_str("export ");
    }
    out.push_str("use ");
    for (idx, (name, alias)) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(name);
        if let Some(a) = alias {
            out.push_str(" as ");
            out.push_str(a);
        }
    }
    out.push_str(" from ");
    out.push_str(&path_tok.text);
    Some(out)
}

/// Canonicalizes `retry=backoff(<N>, max=<max>, base=<base>)` to
/// `retry=backoff(<N>, base=<base>, max=<max>)` on `resource` declarations so
/// named backoff arguments always format in canonical order.
fn canonicalize_resource_retry_tokens(tokens: &[RawToken], ctx: BlockContext) -> Vec<RawToken> {
    if ctx != BlockContext::Component
        || !tokens
            .first()
            .is_some_and(|t| t.kind == TokKind::Name && t.text == "resource")
    {
        return tokens.to_vec();
    }
    let mut depth = 0usize;
    let mut idx = 0usize;
    while idx < tokens.len() {
        let Some(tok) = tokens.get(idx) else { break };
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth = depth.saturating_add(1),
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
            idx = idx.saturating_add(1);
            continue;
        }
        // Match top-level `retry = backoff ( ... )`.
        if depth == 0
            && tok.kind == TokKind::Name
            && tok.text == "retry"
            && tokens
                .get(idx.saturating_add(1))
                .is_some_and(|t| t.kind == TokKind::Mark && t.text == "=")
            && tokens
                .get(idx.saturating_add(2))
                .is_some_and(|t| t.kind == TokKind::Name && t.text == "backoff")
            && tokens
                .get(idx.saturating_add(3))
                .is_some_and(|t| t.kind == TokKind::Mark && t.text == "(")
        {
            let open_idx = idx.saturating_add(3);
            let mut inner_depth = 1usize;
            let mut close_idx = None;
            for (j, t) in tokens.iter().enumerate().skip(open_idx.saturating_add(1)) {
                if t.kind == TokKind::Mark {
                    match t.text.as_str() {
                        "(" | "[" | "{" => inner_depth = inner_depth.saturating_add(1),
                        ")" | "]" | "}" => {
                            inner_depth = inner_depth.saturating_sub(1);
                            if inner_depth == 0 {
                                close_idx = Some(j);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(close) = close_idx {
                let inner = tokens.get(open_idx.saturating_add(1)..close).unwrap_or_default();
                let mut args: Vec<&[RawToken]> = Vec::new();
                let mut start = 0usize;
                let mut arg_depth = 0usize;
                for (k, t) in inner.iter().enumerate() {
                    if t.kind == TokKind::Mark {
                        match t.text.as_str() {
                            "(" | "[" | "{" => arg_depth = arg_depth.saturating_add(1),
                            ")" | "]" | "}" => arg_depth = arg_depth.saturating_sub(1),
                            "," if arg_depth == 0 => {
                                if let Some(slice) = inner.get(start..k)
                                    && !slice.is_empty()
                                {
                                    args.push(slice);
                                }
                                start = k.saturating_add(1);
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(tail) = inner.get(start..)
                    && !tail.is_empty()
                {
                    args.push(tail);
                }
                if args.len() == 3 {
                    let is_named = |slice: &[RawToken], name: &str| {
                        slice
                            .first()
                            .is_some_and(|t| t.kind == TokKind::Name && t.text == name)
                            && slice
                                .get(1)
                                .is_some_and(|t| t.kind == TokKind::Mark && t.text == "=")
                    };
                    if let (Some(&a0), Some(&a1), Some(&a2)) = (args.first(), args.get(1), args.get(2))
                        && is_named(a1, "max")
                        && is_named(a2, "base")
                    {
                        let comma = RawToken {
                            kind: TokKind::Mark,
                            text: ",".to_owned(),
                            had_space_before: false,
                        };
                        let mut out = Vec::with_capacity(tokens.len());
                        out.extend_from_slice(tokens.get(..=open_idx).unwrap_or_default());
                        out.extend_from_slice(a0);
                        out.push(comma.clone());
                        out.extend_from_slice(a2);
                        out.push(comma);
                        out.extend_from_slice(a1);
                        out.extend_from_slice(tokens.get(close..).unwrap_or_default());
                        return out;
                    }
                }
            }
        }
        idx = idx.saturating_add(1);
    }
    tokens.to_vec()
}

/// How top-level (depth-0) `=` tokens on a line should be spaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EqualsMode {
    /// First depth-0 `=` is an assignment/declaration (` = `); any `=` inside
    /// `(...)` or `[...]` is a tight named argument (`a=1`).
    FirstTopLevelSpaced,
    /// Every `=` is a tight attribute or named argument (`width=200`, `a=1`).
    Attribute,
}

fn is_if_case_line(tokens: &[RawToken]) -> bool {
    let words: Vec<&str> = tokens
        .iter()
        .take(3)
        .filter(|t| t.kind == TokKind::Name)
        .map(|t| t.text.as_str())
        .collect();
    matches!(
        words.as_slice(),
        ["if", "case", ..] | ["else", "if", "case"] | ["keep", "if", "case"]
    )
}

fn line_equals_mode(tokens: &[RawToken], ctx: BlockContext) -> EqualsMode {
    let Some(first) = tokens.first() else {
        return EqualsMode::Attribute;
    };

    if is_if_case_line(tokens) {
        return EqualsMode::FirstTopLevelSpaced;
    }

    match ctx {
        BlockContext::Style
        | BlockContext::View
        | BlockContext::Keyframes
        | BlockContext::Routes
        | BlockContext::Needs => {
            return EqualsMode::Attribute;
        }
        BlockContext::Theme | BlockContext::Font => {
            return EqualsMode::FirstTopLevelSpaced;
        }
        BlockContext::PropsOrShape => {
            // `name: Type = default` has spaced `=`.
            return EqualsMode::FirstTopLevelSpaced;
        }
        BlockContext::TestOrTake => {
            if first.kind == TokKind::Name && first.text == "given" {
                return EqualsMode::FirstTopLevelSpaced;
            }
            return EqualsMode::Attribute;
        }
        BlockContext::Top | BlockContext::Component | BlockContext::CodeBlock | BlockContext::Animator => {}
    }

    let head = if first.kind == TokKind::Name && first.text == "export" {
        tokens.get(1)
    } else {
        Some(first)
    };
    if let Some(h) = head
        && h.kind == TokKind::Name
        && matches!(
            h.text.as_str(),
            "state" | "derive" | "let" | "type" | "resource" | "send" | "fn"
        )
    {
        return EqualsMode::FirstTopLevelSpaced;
    }

    // Bare assignment statement: `x = expr` (depth 0 `=` at index 1).
    if first.kind == TokKind::Name
        && tokens
            .get(1)
            .is_some_and(|t| t.kind == TokKind::Mark && t.text == "=")
    {
        return EqualsMode::FirstTopLevelSpaced;
    }

    EqualsMode::Attribute
}

/// Renders a token slice into canonical single-line spacing.
fn render_tokens(tokens: &[RawToken], eq_mode: EqualsMode, ctx: BlockContext) -> String {
    let allow_needs = line_can_have_needs_clause(tokens, ctx);
    render_tokens_inner(tokens, eq_mode, ctx, allow_needs)
}

fn render_tokens_inner(
    tokens: &[RawToken],
    eq_mode: EqualsMode,
    ctx: BlockContext,
    line_allows_needs_clause: bool,
) -> String {
    let mut out = String::new();
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut angle_depth = 0usize;
    let mut ternary_depth = 0usize;
    let mut seen_top_eq = false;
    let mut last_was_spaced_eq = false;
    let mut last_was_generic_close = false;
    let mut in_needs_clause = ctx == BlockContext::Needs;
    let mut seen_needs_clause = ctx == BlockContext::Needs;

    for (i, tok) in tokens.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|idx| tokens.get(idx));
        let next = tokens.get(i.saturating_add(1));
        let next2 = tokens.get(i.saturating_add(2));
        let next3 = tokens.get(i.saturating_add(3));

        // Drop redundant trailing comma directly before `)`, `]`, or `}`.
        if tok.kind == TokKind::Mark
            && tok.text == ","
            && next.is_some_and(|n| {
                n.kind == TokKind::Mark && matches!(n.text.as_str(), ")" | "]" | "}")
            })
        {
            continue;
        }

        let text = if tok.kind == TokKind::Template {
            format_template_literal(&tok.text, |inner| {
                tokenize(inner)
                    .map(|inner_toks| {
                        render_tokens(&inner_toks, EqualsMode::Attribute, BlockContext::CodeBlock)
                    })
                    .unwrap_or_else(|| inner.trim().to_owned())
            })
        } else {
            tok.text.clone()
        };

        let at_top = paren_depth == 0 && bracket_depth == 0 && brace_depth == 0;

        // Exit an inline `needs` capability clause as soon as a whitespace-separated
        // token follows a capability item without an intervening `,` (e.g.
        // `on opened needs ui within 3d` -> `within` starts the next clause).
        if in_needs_clause
            && ctx != BlockContext::Needs
            && !(tok.kind == TokKind::Mark && tok.text == ",")
            && tok.had_space_before
            && prev.is_some_and(|p| {
                !(p.kind == TokKind::Name && p.text == "needs")
                    && !(p.kind == TokKind::Mark && p.text == ",")
            })
        {
            in_needs_clause = false;
        }

        // Enter an inline `needs ...` capability clause ONLY on declarations
        // that support `needs`, at most once per line, never in expression
        // positions (e.g. `when needs < 3`), and only when followed by a valid
        // capability item (`Name` or tight `<placeholder>`).
        let prev_starts_expr = prev.is_some_and(|p| match p.kind {
            TokKind::Name => matches!(p.text.as_str(), "when" | "if" | "and" | "or" | "not"),
            TokKind::Mark => match p.text.as_str() {
                ">" => !last_was_generic_close,
                "==" | "!=" | "<" | "<=" | ">=" | "+" | "-" | "*" | "/" | "%" | "?" | ":" | "??"
                | "=" => true,
                _ => false,
            },
            _ => false,
        });
        let next_starts_capability = next.is_some_and(|n| {
            n.kind == TokKind::Name
                || (n.kind == TokKind::Mark
                    && n.text == "<"
                    && next2.is_some_and(|n2| n2.kind == TokKind::Name && !n2.had_space_before)
                    && next3.is_some_and(|n3| n3.kind == TokKind::Mark && n3.text == ">"))
        });
        if at_top
            && line_allows_needs_clause
            && !seen_needs_clause
            && !prev_starts_expr
            && tok.kind == TokKind::Name
            && tok.text == "needs"
            && next_starts_capability
        {
            in_needs_clause = true;
            seen_needs_clause = true;
        }

        // Classify whether this token opens a generic/placeholder `<` or closes `>`.
        // Primer's generic type constructors (`option<T>`, `list<T>`, `enum<...>`)
        // attach `<` tightly with no leading space, preventing comparisons like
        // `result < 3` or `option < 3` from ever being misclassified as generics.
        let is_generic_open = tok.kind == TokKind::Mark
            && tok.text == "<"
            && (in_needs_clause
                || (!tok.had_space_before
                    && prev.is_some_and(|p| {
                        p.kind == TokKind::Name
                            && matches!(p.text.as_str(), "option" | "list" | "enum")
                    })));
        let is_generic_close = tok.kind == TokKind::Mark && tok.text == ">" && angle_depth > 0;

        // Classify `=` at this position.
        let is_spaced_eq = tok.kind == TokKind::Mark
            && tok.text == "="
            && at_top
            && eq_mode == EqualsMode::FirstTopLevelSpaced
            && !seen_top_eq;
        if is_spaced_eq {
            seen_top_eq = true;
        }

        // Classify `:` at this position.
        let is_style_pseudo_colon =
            ctx == BlockContext::Style && (tok.text == ":" || tok.text == "::") && i == 0;
        let is_ternary_colon =
            tok.kind == TokKind::Mark && tok.text == ":" && ternary_depth > 0;

        // Classify `-` (unary minus vs vendor-prefixed attribute vs binary minus).
        let is_vendor_prefix_minus = tok.kind == TokKind::Mark
            && tok.text == "-"
            && next.is_some_and(|n| {
                n.kind == TokKind::Name
                    && !n.had_space_before
                    && (n.text.starts_with("primer-")
                        || (at_top
                            && next2.is_some_and(|n2| {
                                n2.kind == TokKind::Mark && (n2.text == "=" || n2.text == "(")
                            })))
            });
        let is_unary_minus = tok.kind == TokKind::Mark
            && tok.text == "-"
            && !is_vendor_prefix_minus
            && is_unary_position(prev);

        // Determine whether to emit a single space before `tok`.
        if let Some(p) = prev {
            let need_space = should_space_between(
                p,
                tok,
                i,
                tokens,
                ctx,
                at_top,
                in_needs_clause,
                is_generic_open,
                is_generic_close,
                is_spaced_eq,
                last_was_spaced_eq,
                is_ternary_colon,
                is_vendor_prefix_minus,
                is_unary_minus,
                angle_depth,
                ternary_depth,
            );
            if need_space {
                out.push(' ');
            }
        }

        out.push_str(&text);
        last_was_spaced_eq = is_spaced_eq;
        last_was_generic_close = is_generic_close;

        // Update depth trackers AFTER emitting `tok`.
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" => paren_depth = paren_depth.saturating_add(1),
                ")" => paren_depth = paren_depth.saturating_sub(1),
                "[" => bracket_depth = bracket_depth.saturating_add(1),
                "]" => bracket_depth = bracket_depth.saturating_sub(1),
                "{" => brace_depth = brace_depth.saturating_add(1),
                "}" => brace_depth = brace_depth.saturating_sub(1),
                "<" if is_generic_open => angle_depth = angle_depth.saturating_add(1),
                ">" if is_generic_close => angle_depth = angle_depth.saturating_sub(1),
                "?" => ternary_depth = ternary_depth.saturating_add(1),
                ":" if is_ternary_colon => ternary_depth = ternary_depth.saturating_sub(1),
                _ => {
                    let _ = is_style_pseudo_colon;
                }
            }
        }
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn should_space_between(
    prev: &RawToken,
    curr: &RawToken,
    curr_idx: usize,
    tokens: &[RawToken],
    ctx: BlockContext,
    at_top: bool,
    in_needs_clause: bool,
    is_generic_open: bool,
    is_generic_close: bool,
    is_spaced_eq: bool,
    last_was_spaced_eq: bool,
    is_ternary_colon: bool,
    is_vendor_prefix_minus: bool,
    is_unary_minus: bool,
    angle_depth: usize,
    ternary_depth: usize,
) -> bool {
    let prev_prev = curr_idx.checked_sub(2).and_then(|idx| tokens.get(idx));

    // Inside a `needs` capability clause (`needs a, b.<x>-y, c.<z>2` or indented
    // capability lines), each capability pattern is an indivisible token sequence
    // with zero internal spaces: space ONLY after `needs` and after `,`.
    if in_needs_clause && !(curr.kind == TokKind::Name && curr.text == "needs") {
        if curr.kind == TokKind::Mark && curr.text == "," {
            return false;
        }
        return (prev.kind == TokKind::Name && prev.text == "needs")
            || (prev.kind == TokKind::Mark && prev.text == ",");
    }

    // Never space right after opening delimiters, `.`, `?.`, `..`, `!`, or unary/vendor `-`.
    if prev.kind == TokKind::Mark {
        match prev.text.as_str() {
            "(" | "[" | "." | "?." | ".." | "!" => return false,
            "<" if angle_depth > 0 => return false,
            ":" | "::" if ctx == BlockContext::Style && curr_idx == 1 => return false,
            "=" => return last_was_spaced_eq,
            "-" => {
                let prev_is_vendor = curr.kind == TokKind::Name
                    && !curr.had_space_before
                    && (curr.text.starts_with("primer-")
                        || (at_top
                            && tokens.get(curr_idx.saturating_add(1)).is_some_and(|n| {
                                n.kind == TokKind::Mark && (n.text == "=" || n.text == "(")
                            })));
                let prev_is_unary = !prev_is_vendor && is_unary_position(prev_prev);
                if prev_is_vendor || prev_is_unary {
                    return false;
                }
                return true;
            }
            _ => {}
        }
    }

    // Never space before closing delimiters, `,`, `.`, `?.`, generic `<`/`>`, or type `:`.
    if curr.kind == TokKind::Mark {
        match curr.text.as_str() {
            ")" | "]" | "," | "." | "?." => return false,
            "<" if is_generic_open => return false,
            ">" if is_generic_close => return false,
            "=" => return is_spaced_eq,
            ":" => {
                if is_ternary_colon {
                    return true;
                }
                // `::placeholder` or type annotation `x: T`: no space before `:`.
                return false;
            }
            "(" => {
                // Tight call `foo(` vs spaced grouping `if (a)`, `text (a + b)`, `a + (b)`.
                if is_decl_param_open(tokens, curr_idx)
                    || (ctx == BlockContext::PropsOrShape && curr_idx == 1 && prev.kind == TokKind::Name)
                {
                    return false;
                }
                if prev.kind == TokKind::Name {
                    if is_strict_keyword_before_paren(&prev.text) {
                        return true;
                    }
                    // In Primer, `Cursor::at_call` distinguishes calls (`name(`)
                    // from spaced keywords/tags (`given (x)`, `text (label)`) by
                    // `!placed.spaced`. Preserve `curr.had_space_before` for all
                    // contextual identifiers (including `given`, `when`, `case`,
                    // `expect`, `for`, `else`, `text`) so valid calls like
                    // `given(n)` stay tight while `text (label)` stays spaced.
                    return curr.had_space_before;
                }
                if prev.kind == TokKind::Mark && matches!(prev.text.as_str(), ")" | "]") {
                    return curr.had_space_before;
                }
                return true;
            }
            "[" => {
                // Tight indexing `xs[0]` and array type syntax `Choice[]` when
                // preceded tightly by a value/type token; otherwise spaced list
                // literal `[1, 2]`.
                if !curr.had_space_before
                    && (prev.kind == TokKind::Name
                        || (prev.kind == TokKind::Mark && matches!(prev.text.as_str(), ")" | "]")))
                    && !is_strict_keyword_before_paren(&prev.text)
                {
                    return false;
                }
                return true;
            }
            "-" => {
                if is_vendor_prefix_minus {
                    return true;
                }
                if is_unary_minus {
                    // After `(` / `[` / `=` already returned `false` above; after keyword/mark
                    // like `return -1` or `a + -1`, keep one space.
                    return true;
                }
                return true;
            }
            "?" => return true,
            "{" | "}" => return true,
            _ => return true,
        }
    }

    // Handle `ternary_depth` unused warning cleanly.
    let _ = ternary_depth;

    // Default between any two normal tokens: single space.
    true
}

fn is_unary_position(prev: Option<&RawToken>) -> bool {
    let Some(p) = prev else {
        return true;
    };
    match p.kind {
        TokKind::Mark => !matches!(p.text.as_str(), ")" | "]" | "}"),
        TokKind::Name => matches!(
            p.text.as_str(),
            "if" | "else"
                | "when"
                | "match"
                | "case"
                | "return"
                | "and"
                | "or"
                | "not"
                | "in"
                | "then"
                | "from"
                | "to"
                | "by"
                | "as"
                | "given"
                | "expect"
        ),
        TokKind::Number | TokKind::TimeOfDay | TokKind::String | TokKind::Template | TokKind::Color => {
            false
        }
    }
}

fn is_decl_param_open(tokens: &[RawToken], open_idx: usize) -> bool {
    if open_idx < 2 {
        return false;
    }
    let first = tokens.first().map(|t| t.text.as_str());
    let second = tokens.get(1).map(|t| t.text.as_str());
    let third = tokens.get(2).map(|t| t.text.as_str());
    match (first, second, third) {
        (Some("action" | "fn" | "source" | "send" | "operation"), Some(_), _) if open_idx == 2 => true,
        (Some("export"), Some("fn" | "source" | "send" | "operation"), Some(_)) if open_idx == 3 => true,
        (Some("event"), Some("client" | "server" | "web"), Some(_)) if open_idx == 3 => true,
        (Some("export"), Some("event"), Some("client" | "server" | "web")) if open_idx == 4 => true,
        _ => false,
    }
}

fn is_strict_keyword_before_paren(word: &str) -> bool {
    matches!(word, "if" | "match" | "and" | "or" | "not")
}

/// Whether a logical line can carry an inline `needs <cap>, ...` capability
/// clause in Primer's grammar (excluding `derive`, `state`, `let`, and plain
/// expressions where `needs` may be a regular identifier).
fn line_can_have_needs_clause(tokens: &[RawToken], ctx: BlockContext) -> bool {
    if ctx == BlockContext::Needs {
        return true;
    }
    let Some(first) = tokens.first() else {
        return false;
    };
    if first.kind != TokKind::Name {
        return false;
    }
    let head = if first.text == "export" {
        tokens.get(1)
    } else {
        Some(first)
    };
    head.is_some_and(|h| {
        h.kind == TokKind::Name
            && matches!(
                h.text.as_str(),
                "send" | "source" | "action" | "operation" | "task" | "resource" | "on" | "tag" | "needs"
            )
    })
}

/// Whether `tokens[..eq_idx]` is a whole-value declaration or assignment LHS
/// that accepts a block `match` indented beneath `=` (`derive`, `export derive`,
/// `state`, `let`, `fn`, `export fn`, or plain assignment `name =`).
fn is_whole_value_match_lhs(tokens: &[RawToken], eq_idx: usize) -> bool {
    let Some(first) = tokens.first() else {
        return false;
    };
    if first.kind != TokKind::Name {
        return false;
    }
    let head = if first.text == "export" {
        tokens.get(1)
    } else {
        Some(first)
    };
    if let Some(h) = head
        && h.kind == TokKind::Name
        && matches!(h.text.as_str(), "derive" | "state" | "let" | "fn")
    {
        return true;
    }
    // Plain assignment statement `name =`.
    eq_idx == 1
}

/// Finds the first top-level `=` (depth 0 outside `()`, `[]`, `{}`).
fn find_top_level_equals(tokens: &[RawToken]) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth = depth.saturating_add(1),
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "=" if depth == 0 => return Some(idx),
                _ => {}
            }
        }
    }
    None
}

/// Checks if a block `<lhs> =\n  match s\n    case some(v) => ...\n    case none => ...`
/// is a short 2-arm option match that can collapse cleanly into compact inline
/// `{ ... }` form within `options.max_width`.
fn try_collapse_option_match(
    code: &CodeLine,
    indent_spaces: usize,
    ctx: BlockContext,
    options: FormatOptions,
) -> Option<String> {
    if !matches!(ctx, BlockContext::Component | BlockContext::CodeBlock | BlockContext::Top) {
        return None;
    }
    let joined = code.joined_code();
    let tokens = tokenize(&joined)?;
    // Must end with a top-level `=` on a supported whole-value LHS.
    let eq_idx = find_top_level_equals(&tokens)?;
    if eq_idx != tokens.len().saturating_sub(1) || !is_whole_value_match_lhs(&tokens, eq_idx) {
        return None;
    }

    // Must have exactly one child: a `match <subj>` line with no comments.
    if code.children.len() != 1 {
        return None;
    }
    let BlockItem::Code(match_line) = code.children.first()? else {
        return None;
    };
    if match_line.has_inner_comments() {
        return None;
    }
    let match_toks = tokenize(&match_line.joined_code())?;
    if !match_toks
        .first()
        .is_some_and(|t| t.kind == TokKind::Name && t.text == "match")
    {
        return None;
    }
    let subj_toks = match_toks.get(1..)?;
    if subj_toks.is_empty() {
        return None;
    }

    // Must have exactly 2 case children, no comments/blanks, both option patterns.
    if match_line.children.len() != 2 {
        return None;
    }
    let mut arms: Vec<(String, String)> = Vec::with_capacity(2);
    let mut saw_some = false;
    let mut saw_none = false;

    for child in &match_line.children {
        let BlockItem::Code(case_line) = child else {
            return None;
        };
        if case_line.has_inner_comments() || !case_line.children.is_empty() {
            return None;
        }
        let case_toks = tokenize(&case_line.joined_code())?;
        if !case_toks
            .first()
            .is_some_and(|t| t.kind == TokKind::Name && t.text == "case")
        {
            return None;
        }
        let arrow_pos = case_toks
            .iter()
            .position(|t| t.kind == TokKind::Mark && t.text == "=>")?;
        let pat_toks = case_toks.get(1..arrow_pos)?;
        let val_toks = case_toks.get(arrow_pos.saturating_add(1)..)?;
        if pat_toks.is_empty() || val_toks.is_empty() {
            return None;
        }
        // Reject nested `match` or `if` inside compact arms.
        if val_toks
            .iter()
            .any(|t| t.kind == TokKind::Name && matches!(t.text.as_str(), "match" | "if"))
        {
            return None;
        }

        let pat_str = render_tokens(pat_toks, EqualsMode::Attribute, BlockContext::CodeBlock);
        if pat_str == "none" {
            saw_none = true;
        } else if pat_str.starts_with("some(") && pat_str.ends_with(')') {
            saw_some = true;
        } else {
            return None;
        }
        let val_str = render_tokens(val_toks, EqualsMode::Attribute, BlockContext::CodeBlock);
        arms.push((pat_str, val_str));
    }

    if !(saw_some && saw_none) {
        return None;
    }

    let lhs_toks = tokens.get(..tokens.len().saturating_sub(1))?;
    let lhs_str = render_tokens(lhs_toks, EqualsMode::Attribute, ctx);
    let subj_str = render_tokens(subj_toks, EqualsMode::Attribute, BlockContext::CodeBlock);
    let (p1, v1) = arms.first()?;
    let (p2, v2) = arms.get(1)?;
    let candidate = format!("{lhs_str} = match {subj_str} {{ case {p1} => {v1}, case {p2} => {v2} }}");
    if indent_spaces.saturating_add(candidate.chars().count()) <= options.max_width {
        Some(candidate)
    } else {
        None
    }
}

/// Normalizes a whole-value declaration `<lhs> =` whose sole child is an inline
/// braced `match <subj> { case ... }` (accepted by `primer-compile::whole_value`):
/// expands >2 arms or overlong matches into canonical block form, and collapses
/// short 2-arm option matches onto the declaration line when within `max_width`.
fn try_normalize_child_braced_match(
    code: &CodeLine,
    indent_spaces: usize,
    ctx: BlockContext,
    options: FormatOptions,
) -> Option<Vec<String>> {
    if !matches!(ctx, BlockContext::Component | BlockContext::CodeBlock | BlockContext::Top) {
        return None;
    }
    if code.children.len() != 1 {
        return None;
    }
    let BlockItem::Code(match_line) = code.children.first()? else {
        return None;
    };
    if match_line.has_inner_comments() || !match_line.children.is_empty() {
        return None;
    }
    let lhs_toks = tokenize(&code.joined_code())?;
    let eq_idx = find_top_level_equals(&lhs_toks)?;
    if eq_idx != lhs_toks.len().saturating_sub(1) || !is_whole_value_match_lhs(&lhs_toks, eq_idx) {
        return None;
    }
    let rhs_toks = tokenize(&match_line.joined_code())?;
    let (subj_str, parsed_arms) = parse_braced_match_rhs(&rhs_toks)?;

    let lhs_str = render_tokens(lhs_toks.get(..eq_idx)?, EqualsMode::Attribute, ctx);
    let mut inline_arms = String::new();
    for (idx, (pat, val)) in parsed_arms.iter().enumerate() {
        if idx > 0 {
            inline_arms.push_str(", ");
        }
        inline_arms.push_str("case ");
        inline_arms.push_str(pat);
        inline_arms.push_str(" => ");
        inline_arms.push_str(val);
    }
    let compact_inline = format!("{lhs_str} = match {subj_str} {{ {inline_arms} }}");
    let is_option_two_arm = parsed_arms.len() == 2
        && parsed_arms
            .iter()
            .any(|(p, _)| p.starts_with("some(") && p.ends_with(')'))
        && parsed_arms.iter().any(|(p, _)| p == "none");
    let fits_inline = indent_spaces.saturating_add(compact_inline.chars().count()) <= options.max_width;

    if is_option_two_arm && fits_inline {
        return Some(vec![format!("{}{compact_inline}", " ".repeat(indent_spaces))]);
    }

    if parsed_arms.len() > 2 || !fits_inline {
        return Some(render_expanded_block_match(
            &lhs_str,
            &subj_str,
            parsed_arms,
            indent_spaces,
            ctx,
            options,
        ));
    }
    None
}

fn parse_braced_match_rhs(rhs: &[RawToken]) -> Option<(String, Vec<(String, String)>)> {
    if !rhs
        .first()
        .is_some_and(|t| t.kind == TokKind::Name && t.text == "match")
    {
        return None;
    }
    if !rhs
        .last()
        .is_some_and(|t| t.kind == TokKind::Mark && t.text == "}")
    {
        return None;
    }
    let mut depth = 0usize;
    let mut open_brace = None;
    for (idx, tok) in rhs.iter().enumerate() {
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" | "[" => depth = depth.saturating_add(1),
                ")" | "]" => depth = depth.saturating_sub(1),
                "{" if depth == 0 => {
                    open_brace = Some(idx);
                    break;
                }
                _ => {}
            }
        }
    }
    let open_idx = open_brace?;
    let close_idx = find_matching_close(rhs, open_idx, "{", "}")?;
    if close_idx != rhs.len().saturating_sub(1) {
        return None;
    }
    let subj_toks = rhs.get(1..open_idx)?;
    let inner_toks = rhs.get(open_idx.saturating_add(1)..close_idx)?;
    if subj_toks.is_empty() || inner_toks.is_empty() {
        return None;
    }
    let raw_arms = split_braced_match_arms(inner_toks);
    let mut parsed_arms: Vec<(String, String)> = Vec::with_capacity(raw_arms.len());
    for arm in raw_arms {
        if arm.is_empty() {
            continue;
        }
        if !arm
            .first()
            .is_some_and(|t| t.kind == TokKind::Name && t.text == "case")
        {
            return None;
        }
        let arrow = find_top_level_mark(arm, "=>")?;
        let pat_toks = arm.get(1..arrow)?;
        let val_toks = arm.get(arrow.saturating_add(1)..)?;
        if pat_toks.is_empty() || val_toks.is_empty() {
            return None;
        }
        let pat_str = render_tokens(pat_toks, EqualsMode::Attribute, BlockContext::CodeBlock);
        let val_str = render_tokens(val_toks, EqualsMode::Attribute, BlockContext::CodeBlock);
        parsed_arms.push((pat_str, val_str));
    }
    if parsed_arms.is_empty() {
        return None;
    }
    let subj_str = render_tokens(subj_toks, EqualsMode::Attribute, BlockContext::CodeBlock);
    Some((subj_str, parsed_arms))
}

/// Splits the interior of an inline braced `match { case ... => ..., ... }`
/// into arms without splitting on commas inside OR patterns before `=>`.
fn split_braced_match_arms(tokens: &[RawToken]) -> Vec<&[RawToken]> {
    let mut arms = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut seen_arrow = false;
    for (idx, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth = depth.saturating_add(1),
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "=>" if depth == 0 && !seen_arrow => seen_arrow = true,
                "," if depth == 0 && seen_arrow => {
                    if let Some(slice) = tokens.get(start..idx) {
                        arms.push(slice);
                    }
                    start = idx.saturating_add(1);
                    seen_arrow = false;
                }
                _ => {}
            }
        }
    }
    if let Some(tail) = tokens.get(start..) {
        arms.push(tail);
    }
    arms
}

fn render_expanded_block_match(
    lhs_str: &str,
    subj_str: &str,
    parsed_arms: Vec<(String, String)>,
    indent_spaces: usize,
    ctx: BlockContext,
    options: FormatOptions,
) -> Vec<String> {
    let mut lines = Vec::with_capacity(parsed_arms.len().saturating_add(2));
    let header_line = format!("{lhs_str} =");
    if indent_spaces.saturating_add(header_line.chars().count()) > options.max_width
        && let Some(header_toks) = tokenize(&header_line)
        && let Some(wrapped_hdr) = try_wrap_line(
            &header_toks,
            indent_spaces,
            EqualsMode::FirstTopLevelSpaced,
            ctx,
            options,
        )
    {
        for l in wrapped_hdr.lines() {
            lines.push(l.to_owned());
        }
    } else {
        lines.push(format!("{}{header_line}", " ".repeat(indent_spaces)));
    }
    let match_indent = indent_spaces.saturating_add(2);
    let match_line_text = format!("match {subj_str}");
    if match_indent.saturating_add(match_line_text.chars().count()) > options.max_width
        && let Some(match_toks) = tokenize(&match_line_text)
        && let Some(wrapped) = try_wrap_line(
            &match_toks,
            match_indent,
            EqualsMode::Attribute,
            BlockContext::CodeBlock,
            options,
        )
    {
        for l in wrapped.lines() {
            lines.push(l.to_owned());
        }
    } else {
        lines.push(format!("{}{match_line_text}", " ".repeat(match_indent)));
    }
    let case_indent = indent_spaces.saturating_add(4);
    for (pat, val) in parsed_arms {
        let case_line_text = format!("case {pat} => {val}");
        if case_indent.saturating_add(case_line_text.chars().count()) > options.max_width
            && let Some(case_toks) = tokenize(&case_line_text)
            && let Some(wrapped) = try_wrap_line(
                &case_toks,
                case_indent,
                EqualsMode::Attribute,
                BlockContext::CodeBlock,
                options,
            )
        {
            for l in wrapped.lines() {
                lines.push(l.to_owned());
            }
        } else {
            lines.push(format!("{}{case_line_text}", " ".repeat(case_indent)));
        }
    }
    lines
}

/// Expands a whole-value inline braced `match` on `derive`, `export derive`,
/// `state` (without `persist`), `let`, `fn`, `export fn`, or plain assignment
/// into canonical multi-line block form when it has >2 arms or exceeds
/// `options.max_width`.
fn try_expand_inline_match(
    tokens: &[RawToken],
    indent_spaces: usize,
    ctx: BlockContext,
    options: FormatOptions,
) -> Option<Vec<String>> {
    if !matches!(ctx, BlockContext::Component | BlockContext::CodeBlock | BlockContext::Top) {
        return None;
    }
    let eq_mode = line_equals_mode(tokens, ctx);
    if eq_mode != EqualsMode::FirstTopLevelSpaced {
        return None;
    }
    let eq_idx = find_top_level_equals(tokens)?;
    if !is_whole_value_match_lhs(tokens, eq_idx) {
        return None;
    }
    let rhs = tokens.get(eq_idx.saturating_add(1)..)?;
    let (subj_str, parsed_arms) = parse_braced_match_rhs(rhs)?;

    let single = render_tokens(tokens, eq_mode, ctx);
    let exceeds_width = indent_spaces.saturating_add(single.chars().count()) > options.max_width;
    let needs_expand = parsed_arms.len() > 2 || exceeds_width;
    if !needs_expand {
        return None;
    }

    let lhs_str = render_tokens(tokens.get(..eq_idx)?, EqualsMode::Attribute, ctx);
    Some(render_expanded_block_match(
        &lhs_str,
        &subj_str,
        parsed_arms,
        indent_spaces,
        ctx,
        options,
    ))
}

/// Attempts deterministic multi-line wrapping of a long line by expanding its
/// wrappable `(...)` or `[...]` argument/item lists left-to-right (recursively
/// wrapping both nested items AND any remaining overlong sibling bracket groups
/// in the trailing suffix).
///
/// Strictly obeys `primer-compile/src/lines.rs`: every continuation steps by
/// `+2` spaces (`inner <= above + 2`), zero blank lines inside continuations,
/// and closing delimiters sit at the opening line's indentation.
fn try_wrap_line(
    tokens: &[RawToken],
    indent_spaces: usize,
    eq_mode: EqualsMode,
    ctx: BlockContext,
    options: FormatOptions,
) -> Option<String> {
    let allow_needs = line_can_have_needs_clause(tokens, ctx);
    try_wrap_line_inner(tokens, indent_spaces, eq_mode, ctx, allow_needs, options)
}

fn try_wrap_line_inner(
    tokens: &[RawToken],
    indent_spaces: usize,
    eq_mode: EqualsMode,
    ctx: BlockContext,
    allow_needs: bool,
    options: FormatOptions,
) -> Option<String> {
    let whole_single = render_tokens_inner(tokens, eq_mode, ctx, allow_needs);
    let whole_len = indent_spaces.saturating_add(whole_single.chars().count());
    let (open_idx, close_idx, open_mark, close_mark) =
        find_wrappable_group(tokens, indent_spaces, whole_len, eq_mode, ctx, allow_needs, options)?;

    let prefix_toks = tokens.get(..=open_idx)?;
    let inner_toks = tokens.get(open_idx.saturating_add(1)..close_idx)?;
    let suffix_toks = tokens.get(close_idx..)?;

    let raw_items = split_top_level_commas(inner_toks);
    // Filter trailing empty item if author had a trailing comma.
    let items: Vec<&[RawToken]> = raw_items
        .into_iter()
        .filter(|slice| !slice.is_empty())
        .collect();
    if items.is_empty() {
        return None;
    }

    let prefix_has_top_eq = find_top_level_equals(prefix_toks).is_some();
    let suffix_eq_mode = if eq_mode == EqualsMode::FirstTopLevelSpaced && !prefix_has_top_eq {
        EqualsMode::FirstTopLevelSpaced
    } else {
        EqualsMode::Attribute
    };

    let prefix_rendered = render_tokens_inner(prefix_toks, eq_mode, ctx, allow_needs);
    let suffix_rendered = render_tokens_inner(suffix_toks, suffix_eq_mode, ctx, allow_needs);
    let _ = (open_mark, close_mark);

    let item_indent = indent_spaces.saturating_add(2);
    let mut out = String::new();
    push_spaces(&mut out, indent_spaces);
    out.push_str(&prefix_rendered);
    out.push('\n');

    let rendered_items: Vec<String> = items
        .iter()
        .map(|item| render_tokens(item, EqualsMode::Attribute, ctx))
        .collect();

    if is_packable_group(&items, &rendered_items) {
        let mut line_len = 0usize;
        for (idx, single_item) in rendered_items.iter().enumerate() {
            let is_last = idx.saturating_add(1) == rendered_items.len();
            let item_chars = single_item.chars().count();
            let trailing_comma = usize::from(!is_last);
            if line_len == 0 {
                push_spaces(&mut out, item_indent);
                out.push_str(single_item);
                if !is_last {
                    out.push(',');
                }
                line_len = item_indent
                    .saturating_add(item_chars)
                    .saturating_add(trailing_comma);
            } else {
                let added = 1usize
                    .saturating_add(item_chars)
                    .saturating_add(trailing_comma);
                if line_len.saturating_add(added) <= options.max_width {
                    out.push(' ');
                    out.push_str(single_item);
                    if !is_last {
                        out.push(',');
                    }
                    line_len = line_len.saturating_add(added);
                } else {
                    out.push('\n');
                    push_spaces(&mut out, item_indent);
                    out.push_str(single_item);
                    if !is_last {
                        out.push(',');
                    }
                    line_len = item_indent
                        .saturating_add(item_chars)
                        .saturating_add(trailing_comma);
                }
            }
        }
        if line_len > 0 {
            out.push('\n');
        }
    } else {
        for (idx, (item, single_item)) in items.iter().zip(rendered_items.iter()).enumerate() {
            let is_last = idx.saturating_add(1) == items.len();
            let comma_len = usize::from(!is_last);
            if item_indent
                .saturating_add(single_item.chars().count())
                .saturating_add(comma_len)
                <= options.max_width
            {
                push_spaces(&mut out, item_indent);
                out.push_str(single_item);
                if !is_last {
                    out.push(',');
                }
                out.push('\n');
            } else if let Some(mut wrapped_item) =
                try_wrap_line(item, item_indent, EqualsMode::Attribute, ctx, options)
            {
                while wrapped_item.ends_with('\n') {
                    wrapped_item.pop();
                }
                out.push_str(&wrapped_item);
                if !is_last {
                    out.push(',');
                }
                out.push('\n');
            } else {
                push_spaces(&mut out, item_indent);
                out.push_str(single_item);
                if !is_last {
                    out.push(',');
                }
                out.push('\n');
            }
        }
    }

    // If the trailing suffix after `)`/`]` itself exceeds `max_width` and
    // contains another sibling bracket group (e.g. `[...].at(n) ?? [...].at(n)`),
    // recursively wrap the remaining sibling groups cleanly on the closing line.
    if indent_spaces.saturating_add(suffix_rendered.chars().count()) > options.max_width
        && let Some(wrapped_suffix) = try_wrap_line_inner(
            suffix_toks,
            indent_spaces,
            suffix_eq_mode,
            ctx,
            allow_needs,
            options,
        )
    {
        out.push_str(&wrapped_suffix);
        if !wrapped_suffix.ends_with('\n') {
            out.push('\n');
        }
    } else {
        push_spaces(&mut out, indent_spaces);
        out.push_str(&suffix_rendered);
        out.push('\n');
    }
    Some(out)
}

/// Finds the first top-level `(...)` or `[...]` group on `tokens` whose
/// closing column crosses `options.max_width` (falling back to the last
/// wrappable group when only a trailing non-bracket suffix crosses the limit):
/// - Any group with >= 2 comma-separated items,
/// - Any single-item group whose item contains a nested wrappable group, OR
/// - Any single-item list literal `[...]` (not tight indexing `xs[i]`) or tight
///   call `name(...)` where putting its item on an indented continuation line
///   strictly shrinks line width.
fn find_wrappable_group(
    tokens: &[RawToken],
    indent_spaces: usize,
    whole_len: usize,
    eq_mode: EqualsMode,
    ctx: BlockContext,
    allow_needs: bool,
    options: FormatOptions,
) -> Option<(usize, usize, &'static str, &'static str)> {
    let mut fallback: Option<(usize, usize, &'static str, &'static str)> = None;
    let mut i = 0usize;
    while let Some(tok) = tokens.get(i) {
        if tok.kind == TokKind::Mark && (tok.text == "(" || tok.text == "[") {
            let (open_m, close_m) = if tok.text == "(" { ("(", ")") } else { ("[", "]") };
            if let Some(close_idx) = find_matching_close(tokens, i, open_m, close_m) {
                let inner = tokens.get(i.saturating_add(1)..close_idx).unwrap_or_default();
                let parts: Vec<&[RawToken]> = split_top_level_commas(inner)
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                let eligible = if parts.len() >= 2 {
                    true
                } else if parts.len() == 1 {
                    let only = parts.first().copied().unwrap_or_default();
                    let item_indent = indent_spaces.saturating_add(2);
                    let only_rendered = render_tokens(only, EqualsMode::Attribute, ctx);
                    let only_len = item_indent.saturating_add(only_rendered.chars().count());
                    if find_wrappable_group(
                        only,
                        item_indent,
                        only_len,
                        EqualsMode::Attribute,
                        ctx,
                        false,
                        options,
                    )
                    .is_some()
                    {
                        true
                    } else {
                        let prev = i.checked_sub(1).and_then(|idx| tokens.get(idx));
                        let is_tight_index = open_m == "["
                            && !tok.had_space_before
                            && prev.is_some_and(|p| {
                                (p.kind == TokKind::Name
                                    && !is_strict_keyword_before_paren(&p.text))
                                    || (p.kind == TokKind::Mark
                                        && matches!(p.text.as_str(), ")" | "]"))
                            });
                        let is_list_literal = open_m == "[" && !is_tight_index;
                        let is_call = open_m == "("
                            && (is_decl_param_open(tokens, i)
                                || (!tok.had_space_before
                                    && prev.is_some_and(|p| {
                                        p.kind == TokKind::Name
                                            && !is_strict_keyword_before_paren(&p.text)
                                    })));
                        let is_short_simple_single_call_arg = is_call
                            && !is_decl_param_open(tokens, i)
                            && only_rendered.chars().count() <= 24
                            && is_simple_packable_item(only, &only_rendered);
                        let is_grouping_with_nested_group = open_m == "("
                            && !is_call
                            && only.iter().any(|t| {
                                t.kind == TokKind::Mark && (t.text == "(" || t.text == "[")
                            });
                        (is_list_literal
                            || is_grouping_with_nested_group
                            || (is_call && !is_short_simple_single_call_arg))
                            && only_len < whole_len
                    }
                } else {
                    false
                };

                if eligible {
                    let up_to_open = tokens.get(..=i).unwrap_or_default();
                    let open_col = indent_spaces.saturating_add(
                        render_tokens_inner(up_to_open, eq_mode, ctx, allow_needs)
                            .chars()
                            .count(),
                    );
                    let up_to_close = tokens.get(..=close_idx).unwrap_or_default();
                    let close_col = indent_spaces.saturating_add(
                        render_tokens_inner(up_to_close, eq_mode, ctx, allow_needs)
                            .chars()
                            .count(),
                    );
                    if close_col > options.max_width {
                        if open_col > options.max_width && fallback.is_some() {
                            return fallback;
                        }
                        return Some((i, close_idx, open_m, close_m));
                    }
                    fallback = Some((i, close_idx, open_m, close_m));
                }
                i = close_idx.saturating_add(1);
                continue;
            }
        }
        i = i.saturating_add(1);
    }

    fallback
}

/// Whether `tokens` is a single simple atom (bare identifier, primitive literal,
/// or negated number/duration literal).
fn is_simple_atom(tokens: &[RawToken]) -> bool {
    match tokens {
        [tok] => matches!(
            tok.kind,
            TokKind::Name | TokKind::String | TokKind::Number | TokKind::Color | TokKind::TimeOfDay
        ),
        [minus, num] => {
            minus.kind == TokKind::Mark && minus.text == "-" && num.kind == TokKind::Number
        }
        _ => false,
    }
}

/// Whether a single argument or list item is simple enough for compact
/// multi-item bin-packing:
/// - Bare identifier (`flock`, `true`, `none`), OR
/// - Short primitive literal (`"foo"`, `42`, `-5`, `500ms`, `#fff`), OR
/// - Flat `name=ident` / `name=literal` pair with no nested `()`, `[]`, `{}`,
///   ternary `? :`, or `=>`, and rendered length `<= 28` chars.
fn is_simple_packable_item(item: &[RawToken], rendered: &str) -> bool {
    if rendered.chars().count() > 28 {
        return false;
    }
    if item.iter().any(|t| {
        t.kind == TokKind::Mark
            && matches!(
                t.text.as_str(),
                "(" | ")" | "[" | "]" | "{" | "}" | "?" | ":" | "=>" | "??"
            )
    }) {
        return false;
    }
    if is_simple_atom(item) {
        return true;
    }
    matches!(
        item,
        [name, eq, value @ ..]
            if name.kind == TokKind::Name
                && eq.kind == TokKind::Mark
                && eq.text == "="
                && is_simple_atom(value)
    )
}

/// Whether a wrapped `(...)` or `[...]` group with `>= 2` items should be
/// greedily bin-packed onto continuation lines up to `max_width`.
fn is_packable_group(items: &[&[RawToken]], rendered_items: &[String]) -> bool {
    items.len() >= 2
        && items
            .iter()
            .zip(rendered_items.iter())
            .all(|(item, rendered)| is_simple_packable_item(item, rendered))
}

fn find_matching_close(
    tokens: &[RawToken],
    open_idx: usize,
    open_mark: &str,
    close_mark: &str,
) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        if tok.kind == TokKind::Mark {
            if tok.text == open_mark {
                depth = depth.saturating_add(1);
            } else if tok.text == close_mark {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
        }
    }
    None
}

fn find_top_level_mark(tokens: &[RawToken], mark: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate() {
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth = depth.saturating_add(1),
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                other if depth == 0 && other == mark => return Some(idx),
                _ => {}
            }
        }
    }
    None
}

fn split_top_level_commas(tokens: &[RawToken]) -> Vec<&[RawToken]> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut angle_depth = 0usize;

    for (idx, tok) in tokens.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|p| tokens.get(p));
        if tok.kind == TokKind::Mark {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth = depth.saturating_add(1),
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "<" if !tok.had_space_before
                    && prev.is_some_and(|p| {
                        p.kind == TokKind::Name
                            && matches!(p.text.as_str(), "option" | "list" | "enum")
                    }) =>
                {
                    angle_depth = angle_depth.saturating_add(1);
                }
                ">" if angle_depth > 0 => {
                    angle_depth = angle_depth.saturating_sub(1);
                }
                "," if depth == 0 && angle_depth == 0 => {
                    if let Some(slice) = tokens.get(start..idx) {
                        parts.push(slice);
                    }
                    start = idx.saturating_add(1);
                }
                _ => {}
            }
        }
    }
    if let Some(tail) = tokens.get(start..) {
        parts.push(tail);
    }
    parts
}

fn first_word(text: &str) -> &str {
    text.split_whitespace().next().unwrap_or_default()
}

fn second_word(text: &str) -> &str {
    text.split_whitespace().nth(1).unwrap_or_default()
}

fn push_spaces(out: &mut String, count: usize) {
    for _ in 0..count {
        out.push(' ');
    }
}
