//! Metered AST-based WGSL premultiplied-alpha checker for Primer declarative
//! color-output shader hooks (`shader`, `shader-effect`, `shader-paint`).
//!
//! Primer composites fragment outputs from `@fragment` hooks and
//! `fn paint(... NuxPaint ...)` hooks with premultiplied alpha. Returning
//! non-opaque RGB without scaling by alpha (`vec4<f32>(rgb, a)`) leaks
//! unattenuated color across transparent pixels.
//!
//! Instead of brittle regular expressions, this module lexes comments/tokens
//! with exact source byte offsets, identifies color-output entry functions
//! (ignoring helper math functions and intermediate multi-pass `@pass`
//! buffers), parses each entry body into a lexically-scoped expression AST,
//! and verifies the premultiplied-alpha invariant: whenever the returned
//! alpha expression equals zero, every returned RGB component vanishes (or is
//! explicitly bounded by alpha, such as `min(rgb, vec3(a))` or
//! `clamp(rgb, vec3(0.0), vec3(a))`).

use std::collections::{HashMap, HashSet};

use crate::check::meter::Meter;
use crate::syntax::{Pos, Span};
use crate::wgsl::WgslProblem;

/// Maximum AST / evaluation recursion depth so adversarial nesting can never
/// overflow the stack.
const MAX_DEPTH: usize = 64;

/// Maximum number of disjunctive zero-cases tracked when splitting `a * b == 0`.
const MAX_ZERO_CASES: usize = 8;

/// Maximum fixed-point passes for analyzing same-file `vec4` helper functions.
const MAX_HELPER_PASSES: usize = 8;

/// Maximum helper-call inlining depth when inspecting a non-premultiplied helper
/// call returned directly from a color-output entry function.
const MAX_HELPER_CALL_DEPTH: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokKind<'a> {
    Ident(&'a str),
    Number(&'a str),
    At,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    LAngle,
    RAngle,
    Comma,
    Colon,
    Semi,
    Dot,
    Eq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Arrow,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    EqEq,
    BangEq,
    Le,
    Ge,
    AndAnd,
    OrOr,
    Shl,
    Shr,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Tok<'a> {
    kind: TokKind<'a>,
    start: usize,
    end: usize,
}

/// Checks `source` for non-premultiplied alpha returns inside declarative
/// color-output entry functions (`@fragment` final pass and `fn paint(p: NuxPaint)`).
pub(crate) fn check(source: &str, meter: &Meter, problems: &mut Vec<WgslProblem>) {
    let toks = lex(source, meter);
    if meter.out() || toks.is_empty() {
        return;
    }
    let line_starts = compute_line_starts(source, meter);
    if meter.out() {
        return;
    }
    let pass_lines = collect_pass_directive_lines(source, meter);
    if meter.out() {
        return;
    }

    let extracted = extract_fns(source, &toks, &line_starts, &pass_lines, meter);
    if meter.out() {
        return;
    }

    let premultiplied_helpers = compute_premultiplied_helpers(
        &toks,
        &extracted.vec4_helpers,
        &extracted.module_consts,
        meter,
    );
    if meter.out() {
        return;
    }

    let helpers_by_name: HashMap<&str, &Vec4HelperFn<'_>> = extracted
        .vec4_helpers
        .iter()
        .map(|h| (h.fn_name, h))
        .collect();

    for entry in extracted.entries {
        meter.charge(1);
        if meter.out() {
            return;
        }
        let Some(body_toks) = toks.get(entry.body_start..entry.body_end) else {
            continue;
        };
        check_entry_body(
            source,
            &line_starts,
            entry.fn_name,
            &toks,
            body_toks,
            &extracted.module_consts,
            &helpers_by_name,
            &premultiplied_helpers,
            meter,
            problems,
        );
        if meter.out() {
            return;
        }
    }
}

fn compute_line_starts(source: &str, meter: &Meter) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in source.as_bytes().iter().enumerate() {
        meter.charge(1);
        if meter.out() {
            return Vec::new();
        }
        if *b == b'\n' {
            starts.push(idx.saturating_add(1));
        }
    }
    starts
}

fn byte_to_pos(source: &str, line_starts: &[usize], byte_offset: usize) -> Pos {
    let clamped = byte_offset.min(source.len());
    let line_idx = match line_starts.binary_search(&clamped) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let line_start = line_starts.get(line_idx).copied().unwrap_or(0);
    let col = source
        .get(line_start..clamped)
        .map_or(0, |slice| slice.chars().count())
        .saturating_add(1);
    let line = u32::try_from(line_idx.saturating_add(1)).unwrap_or(u32::MAX);
    let col = u32::try_from(col).unwrap_or(u32::MAX);
    Pos::new(line, col)
}

fn byte_span(source: &str, line_starts: &[usize], start: usize, end: usize) -> Span {
    Span::new(
        byte_to_pos(source, line_starts, start),
        byte_to_pos(source, line_starts, end),
    )
}

/// Collects 1-based line numbers of `/// @pass ...` doc directives outside
/// block comments and `struct Inputs { ... }`, mirroring
/// `scripted_resource_compiler::shader::hooks::parse_pass_directives`.
fn collect_pass_directive_lines(source: &str, meter: &Meter) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut block_depth = 0usize;
    let mut in_inputs = false;
    let mut inputs_brace_depth = 0usize;
    for (idx, raw_line) in source.lines().enumerate() {
        meter.charge(1);
        if meter.out() {
            return Vec::new();
        }
        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut saw_code = false;
        let mut code_buf = String::new();
        let mut doc: Option<&str> = None;
        while i < bytes.len() {
            meter.charge(1);
            if meter.out() {
                return Vec::new();
            }
            let b = bytes.get(i).copied().unwrap_or(0);
            let next = bytes.get(i.saturating_add(1)).copied().unwrap_or(0);
            if block_depth > 0 {
                if b == b'/' && next == b'*' {
                    block_depth = block_depth.saturating_add(1);
                    i = i.saturating_add(2);
                } else if b == b'*' && next == b'/' {
                    block_depth = block_depth.saturating_sub(1);
                    if block_depth == 0 {
                        code_buf.push(' ');
                    }
                    i = i.saturating_add(2);
                } else {
                    i = i.saturating_add(1);
                }
                continue;
            }
            if b == b'/' && next == b'/' {
                if !saw_code
                    && bytes.get(i.saturating_add(2)).copied() == Some(b'/')
                    && let Some(rest) = raw_line.get(i.saturating_add(3)..)
                {
                    doc = Some(rest);
                }
                break;
            }
            if b == b'/' && next == b'*' {
                block_depth = 1;
                i = i.saturating_add(2);
                continue;
            }
            if !b.is_ascii_whitespace() {
                saw_code = true;
            }
            if let Some(ch) = raw_line.get(i..).and_then(|s| s.chars().next()) {
                code_buf.push(ch);
                i = i.saturating_add(ch.len_utf8());
            } else {
                i = i.saturating_add(1);
            }
        }

        let code_trimmed = code_buf.trim();
        if !in_inputs {
            if let Some(doc_text) = doc {
                let d = doc_text.trim_start();
                if let Some(rest) = d.strip_prefix("@pass")
                    && rest.bytes().next().is_some_and(|b| b.is_ascii_whitespace())
                    && !rest.trim().is_empty()
                {
                    lines.push(idx.saturating_add(1));
                }
            }
            if line_declares_struct_inputs(code_trimmed, meter) {
                in_inputs = true;
                for ch in code_trimmed.chars() {
                    if ch == '{' {
                        inputs_brace_depth = inputs_brace_depth.saturating_add(1);
                    } else if ch == '}' {
                        inputs_brace_depth = inputs_brace_depth.saturating_sub(1);
                    }
                }
                if inputs_brace_depth == 0 && code_trimmed.contains('}') {
                    in_inputs = false;
                }
            }
        } else {
            for ch in code_trimmed.chars() {
                if ch == '{' {
                    inputs_brace_depth = inputs_brace_depth.saturating_add(1);
                } else if ch == '}' {
                    inputs_brace_depth = inputs_brace_depth.saturating_sub(1);
                }
            }
            if inputs_brace_depth == 0 && code_trimmed.contains('}') {
                in_inputs = false;
            }
        }
    }
    lines
}

fn line_declares_struct_inputs(code: &str, meter: &Meter) -> bool {
    let bytes = code.as_bytes();
    let mut search_from = 0usize;
    while let Some(rel) = code.get(search_from..).and_then(|s| s.find("struct")) {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let pos = search_from.saturating_add(rel);
        let before_ok = pos == 0
            || bytes
                .get(pos.saturating_sub(1))
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        let after_kw_pos = pos.saturating_add("struct".len());
        search_from = after_kw_pos;
        if !before_ok {
            continue;
        }
        let Some(after_kw) = code.get(after_kw_pos..) else {
            break;
        };
        if !after_kw.bytes().next().is_some_and(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let after_name_start = after_kw.trim_start();
        if let Some(after_name) = after_name_start.strip_prefix("Inputs")
            && after_name
                .bytes()
                .next()
                .is_none_or(|b| b.is_ascii_whitespace() || b == b'{')
        {
            return true;
        }
    }
    false
}

fn lex<'a>(source: &'a str, meter: &Meter) -> Vec<Tok<'a>> {
    let bytes = source.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0usize;
    let mut block_depth = 0usize;

    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return Vec::new();
        }
        let b = bytes.get(i).copied().unwrap_or(0);
        let next = bytes.get(i.saturating_add(1)).copied().unwrap_or(0);

        if block_depth > 0 {
            if b == b'/' && next == b'*' {
                block_depth = block_depth.saturating_add(1);
                i = i.saturating_add(2);
            } else if b == b'*' && next == b'/' {
                block_depth = block_depth.saturating_sub(1);
                i = i.saturating_add(2);
            } else {
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && next == b'/' {
            i = i.saturating_add(2);
            while i < bytes.len() && bytes.get(i).copied() != Some(b'\n') {
                meter.charge(1);
                if meter.out() {
                    return Vec::new();
                }
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && next == b'*' {
            block_depth = 1;
            i = i.saturating_add(2);
            continue;
        }
        if b.is_ascii_whitespace() {
            i = i.saturating_add(1);
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i = i.saturating_add(1);
            while i < bytes.len() {
                let c = bytes.get(i).copied().unwrap_or(0);
                if c.is_ascii_alphanumeric() || c == b'_' {
                    i = i.saturating_add(1);
                } else {
                    break;
                }
            }
            if let Some(ident) = source.get(start..i) {
                toks.push(Tok { kind: TokKind::Ident(ident), start, end: i });
            }
            continue;
        }
        // Numeric literal: `0`, `1.`, `1.0f`, `.5`, `1e-3`, `0x10u`.
        if b.is_ascii_digit() || (b == b'.' && next.is_ascii_digit()) {
            let start = i;
            if b == b'0' && matches!(next, b'x' | b'X') {
                i = i.saturating_add(2);
                while i < bytes.len() {
                    let c = bytes.get(i).copied().unwrap_or(0);
                    if c.is_ascii_hexdigit() || matches!(c, b'u' | b'i' | b'f' | b'h' | b'p' | b'P' | b'.') {
                        i = i.saturating_add(1);
                    } else {
                        break;
                    }
                }
            } else {
                let mut saw_dot = b == b'.';
                i = i.saturating_add(1);
                while i < bytes.len() {
                    let c = bytes.get(i).copied().unwrap_or(0);
                    if c.is_ascii_digit() {
                        i = i.saturating_add(1);
                    } else if c == b'.' && !saw_dot {
                        saw_dot = true;
                        i = i.saturating_add(1);
                    } else if matches!(c, b'e' | b'E') {
                        i = i.saturating_add(1);
                        if matches!(bytes.get(i).copied(), Some(b'+' | b'-')) {
                            i = i.saturating_add(1);
                        }
                    } else if matches!(c, b'f' | b'F' | b'h' | b'H' | b'u' | b'U' | b'i' | b'I') {
                        i = i.saturating_add(1);
                        break;
                    } else {
                        break;
                    }
                }
            }
            if let Some(num) = source.get(start..i) {
                toks.push(Tok { kind: TokKind::Number(num), start, end: i });
            }
            continue;
        }

        // Two-character punctuators.
        let two = match (b, next) {
            (b'-', b'>') => Some(TokKind::Arrow),
            (b'+', b'=') => Some(TokKind::PlusEq),
            (b'-', b'=') => Some(TokKind::MinusEq),
            (b'*', b'=') => Some(TokKind::StarEq),
            (b'/', b'=') => Some(TokKind::SlashEq),
            (b'=', b'=') => Some(TokKind::EqEq),
            (b'!', b'=') => Some(TokKind::BangEq),
            (b'<', b'=') => Some(TokKind::Le),
            (b'>', b'=') => Some(TokKind::Ge),
            (b'&', b'&') => Some(TokKind::AndAnd),
            (b'|', b'|') => Some(TokKind::OrOr),
            (b'<', b'<') => Some(TokKind::Shl),
            (b'>', b'>') => Some(TokKind::Shr),
            _ => None,
        };
        if let Some(kind) = two {
            let end = i.saturating_add(2);
            toks.push(Tok { kind, start: i, end });
            i = end;
            continue;
        }

        let single = match b {
            b'@' => TokKind::At,
            b'(' => TokKind::LParen,
            b')' => TokKind::RParen,
            b'{' => TokKind::LBrace,
            b'}' => TokKind::RBrace,
            b'[' => TokKind::LBracket,
            b']' => TokKind::RBracket,
            b'<' => TokKind::LAngle,
            b'>' => TokKind::RAngle,
            b',' => TokKind::Comma,
            b':' => TokKind::Colon,
            b';' => TokKind::Semi,
            b'.' => TokKind::Dot,
            b'=' => TokKind::Eq,
            b'+' => TokKind::Plus,
            b'-' => TokKind::Minus,
            b'*' => TokKind::Star,
            b'/' => TokKind::Slash,
            b'%' => TokKind::Percent,
            b'!' => TokKind::Bang,
            b'&' => TokKind::Amp,
            b'|' => TokKind::Pipe,
            b'^' => TokKind::Caret,
            b'~' => TokKind::Tilde,
            _ => TokKind::Other,
        };
        // Advance by full UTF-8 character width for any non-ASCII bytes.
        let step = if b.is_ascii() {
            1
        } else {
            source
                .get(i..)
                .and_then(|s| s.chars().next())
                .map_or(1, char::len_utf8)
        };
        let end = i.saturating_add(step);
        toks.push(Tok { kind: single, start: i, end });
        i = end;
    }

    toks
}

struct ColorEntryFn<'a> {
    fn_name: &'a str,
    body_start: usize,
    body_end: usize,
}

struct Vec4HelperFn<'a> {
    fn_name: &'a str,
    /// Positional parameters `(name, is_float_vec4)`.
    params: Vec<(&'a str, bool)>,
    body_start: usize,
    body_end: usize,
}

struct ModuleConst<'a> {
    name: &'a str,
    expr_start: usize,
    expr_end: usize,
}

struct ExtractedModule<'a> {
    entries: Vec<ColorEntryFn<'a>>,
    vec4_helpers: Vec<Vec4HelperFn<'a>>,
    module_consts: Vec<ModuleConst<'a>>,
}

fn extract_fns<'a>(
    source: &'a str,
    toks: &[Tok<'a>],
    line_starts: &[usize],
    pass_lines: &[usize],
    meter: &Meter,
) -> ExtractedModule<'a> {
    let mut all_fragments: Vec<(ColorEntryFn<'a>, usize)> = Vec::new();
    let mut paint_entries: Vec<ColorEntryFn<'a>> = Vec::new();
    let mut vec4_helpers: Vec<Vec4HelperFn<'a>> = Vec::new();
    let mut module_consts: Vec<ModuleConst<'a>> = Vec::new();

    let mut i = 0usize;
    let mut brace_depth = 0usize;
    let mut pending_fragment = false;
    let mut pending_vertex_or_compute = false;

    while i < toks.len() {
        meter.charge(1);
        if meter.out() {
            return ExtractedModule {
                entries: Vec::new(),
                vec4_helpers: Vec::new(),
                module_consts: Vec::new(),
            };
        }
        let Some(tok) = toks.get(i) else { break };
        match tok.kind {
            TokKind::LBrace => {
                brace_depth = brace_depth.saturating_add(1);
                pending_fragment = false;
                pending_vertex_or_compute = false;
                i = i.saturating_add(1);
                continue;
            }
            TokKind::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
                pending_fragment = false;
                pending_vertex_or_compute = false;
                i = i.saturating_add(1);
                continue;
            }
            TokKind::Semi if brace_depth == 0 => {
                pending_fragment = false;
                pending_vertex_or_compute = false;
                i = i.saturating_add(1);
                continue;
            }
            TokKind::At if brace_depth == 0 => {
                if let Some(Tok { kind: TokKind::Ident(attr), .. }) = toks.get(i.saturating_add(1)) {
                    if *attr == "fragment" {
                        pending_fragment = true;
                    } else if matches!(*attr, "vertex" | "compute") {
                        pending_vertex_or_compute = true;
                    }
                    i = i.saturating_add(2);
                    // Skip optional attribute argument list `(...)`.
                    if toks.get(i).is_some_and(|t| t.kind == TokKind::LParen) {
                        i = skip_balanced(toks, i, TokKind::LParen, TokKind::RParen, meter);
                    }
                    continue;
                }
                i = i.saturating_add(1);
                continue;
            }
            TokKind::Ident("const") if brace_depth == 0 => {
                pending_fragment = false;
                pending_vertex_or_compute = false;
                i = i.saturating_add(1);
                if let Some(Tok { kind: TokKind::Ident(name), .. }) = toks.get(i).copied() {
                    i = i.saturating_add(1);
                    let mut angle = 0usize;
                    let mut paren = 0usize;
                    while i < toks.len() {
                        meter.charge(1);
                        if meter.out() {
                            return ExtractedModule {
                                entries: Vec::new(),
                                vec4_helpers: Vec::new(),
                                module_consts: Vec::new(),
                            };
                        }
                        match toks.get(i).map(|t| t.kind) {
                            Some(TokKind::LAngle) => angle = angle.saturating_add(1),
                            Some(TokKind::RAngle) => angle = angle.saturating_sub(1),
                            Some(TokKind::Shr) => angle = angle.saturating_sub(2),
                            Some(TokKind::LParen) => paren = paren.saturating_add(1),
                            Some(TokKind::RParen) => paren = paren.saturating_sub(1),
                            Some(TokKind::Eq) if angle == 0 && paren == 0 => {
                                let expr_start = i.saturating_add(1);
                                let mut expr_end = expr_start;
                                let mut p_depth = 0usize;
                                while expr_end < toks.len() {
                                    meter.charge(1);
                                    if meter.out() {
                                        return ExtractedModule {
                                            entries: Vec::new(),
                                            vec4_helpers: Vec::new(),
                                            module_consts: Vec::new(),
                                        };
                                    }
                                    match toks.get(expr_end).map(|t| t.kind) {
                                        Some(TokKind::LParen) => p_depth = p_depth.saturating_add(1),
                                        Some(TokKind::RParen) => p_depth = p_depth.saturating_sub(1),
                                        Some(TokKind::Semi) if p_depth == 0 => break,
                                        _ => {}
                                    }
                                    expr_end = expr_end.saturating_add(1);
                                }
                                module_consts.push(ModuleConst { name, expr_start, expr_end });
                                i = expr_end.saturating_add(1);
                                break;
                            }
                            Some(TokKind::Semi) if angle == 0 && paren == 0 => {
                                i = i.saturating_add(1);
                                break;
                            }
                            _ => {}
                        }
                        i = i.saturating_add(1);
                    }
                    continue;
                }
                continue;
            }
            TokKind::Ident("fn") if brace_depth == 0 => {
                let is_fragment = pending_fragment;
                let is_non_color_stage = pending_vertex_or_compute;
                pending_fragment = false;
                pending_vertex_or_compute = false;

                let fn_start_byte = tok.start;
                let Some(Tok { kind: TokKind::Ident(fn_name), .. }) = toks.get(i.saturating_add(1))
                else {
                    i = i.saturating_add(1);
                    continue;
                };
                let params_open = i.saturating_add(2);
                if toks.get(params_open).is_none_or(|t| t.kind != TokKind::LParen) {
                    i = params_open;
                    continue;
                }
                let after_params =
                    skip_balanced(toks, params_open, TokKind::LParen, TokKind::RParen, meter);
                if meter.out() {
                    return ExtractedModule {
                        entries: Vec::new(),
                        vec4_helpers: Vec::new(),
                        module_consts: Vec::new(),
                    };
                }
                let params_close = after_params.saturating_sub(1);
                let params_slice = toks
                    .get(params_open.saturating_add(1)..params_close)
                    .unwrap_or(&[]);

                // Find opening `{` of function body.
                let mut body_brace = after_params;
                while body_brace < toks.len()
                    && toks.get(body_brace).is_some_and(|t| t.kind != TokKind::LBrace)
                {
                    meter.charge(1);
                    if meter.out() {
                        return ExtractedModule {
                            entries: Vec::new(),
                            vec4_helpers: Vec::new(),
                            module_consts: Vec::new(),
                        };
                    }
                    body_brace = body_brace.saturating_add(1);
                }
                if body_brace >= toks.len() {
                    break;
                }
                let ret_slice = toks.get(after_params..body_brace).unwrap_or(&[]);
                let after_body =
                    skip_balanced(toks, body_brace, TokKind::LBrace, TokKind::RBrace, meter);
                if meter.out() {
                    return ExtractedModule {
                        entries: Vec::new(),
                        vec4_helpers: Vec::new(),
                        module_consts: Vec::new(),
                    };
                }
                let body_end = after_body.saturating_sub(1);

                let returns_vec4 = return_type_is_vec4(ret_slice);
                let is_paint = !is_non_color_stage
                    && !is_fragment
                    && *fn_name == "paint"
                    && params_have_nux_paint(params_slice)
                    && returns_vec4;

                if is_fragment && returns_vec4 {
                    let fn_line =
                        usize::try_from(byte_to_pos(source, line_starts, fn_start_byte).line)
                            .unwrap_or(0);
                    all_fragments.push((
                        ColorEntryFn {
                            fn_name,
                            body_start: body_brace.saturating_add(1),
                            body_end,
                        },
                        fn_line,
                    ));
                } else if is_paint {
                    paint_entries.push(ColorEntryFn {
                        fn_name,
                        body_start: body_brace.saturating_add(1),
                        body_end,
                    });
                } else if !is_non_color_stage && !is_fragment && returns_vec4 {
                    let params = extract_helper_params(params_slice, meter);
                    vec4_helpers.push(Vec4HelperFn {
                        fn_name,
                        params,
                        body_start: body_brace.saturating_add(1),
                        body_end,
                    });
                }

                i = after_body;
                continue;
            }
            _ => {
                if brace_depth == 0
                    && matches!(tok.kind, TokKind::Ident("struct" | "var" | "alias" | "override" | "enable" | "requires" | "diagnostic"))
                {
                    pending_fragment = false;
                    pending_vertex_or_compute = false;
                }
                i = i.saturating_add(1);
            }
        }
    }

    // Multi-pass shaders (`/// @pass ...`): earlier passes write intermediate
    // offscreen textures (which may hold arbitrary simulation/data channels);
    // only the final `@pass` (the last pass in declaration order, matching
    // `nxif::validate_multipass_dag`) outputs composited premultiplied color.
    let mut out = paint_entries;
    if pass_lines.len() >= 2 {
        if let Some(&last_pass_line) = pass_lines.last() {
            if let Some((final_ep, _)) = all_fragments
                .into_iter()
                .find(|(_, fn_line)| *fn_line >= last_pass_line)
            {
                out.push(final_ep);
            }
        }
    } else {
        for (ep, _) in all_fragments {
            out.push(ep);
        }
    }
    ExtractedModule { entries: out, vec4_helpers, module_consts }
}

/// Extracts `(param_name, is_float_vec4)` for every parameter of a helper function.
fn extract_helper_params<'a>(param_toks: &[Tok<'a>], meter: &Meter) -> Vec<(&'a str, bool)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < param_toks.len() {
        meter.charge(1);
        if meter.out() {
            return Vec::new();
        }
        match param_toks.get(i).map(|t| t.kind) {
            Some(TokKind::LParen | TokKind::LAngle) => depth = depth.saturating_add(1),
            Some(TokKind::RParen | TokKind::RAngle) => depth = depth.saturating_sub(1),
            Some(TokKind::Colon) if depth == 0 => {
                if let Some(Tok { kind: TokKind::Ident(param_name), .. }) =
                    i.checked_sub(1).and_then(|prev| param_toks.get(prev))
                {
                    let is_vec4 = match param_toks.get(i.saturating_add(1)).map(|t| t.kind) {
                        Some(TokKind::Ident("vec4f" | "vec4h")) => true,
                        Some(TokKind::Ident("vec4")) => {
                            if param_toks
                                .get(i.saturating_add(2))
                                .is_some_and(|t| t.kind == TokKind::LAngle)
                            {
                                matches!(
                                    param_toks.get(i.saturating_add(3)).map(|t| t.kind),
                                    Some(TokKind::Ident("f32" | "f16"))
                                )
                            } else {
                                true
                            }
                        }
                        _ => false,
                    };
                    out.push((*param_name, is_vec4));
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    out
}

/// Identifies same-file `fn ... -> vec4<f32>` helper functions whose return
/// values preserve premultiplied alpha whenever their `vec4` arguments are
/// premultiplied (e.g. Porter-Duff compositing helpers like `glaze` or `puff`).
fn compute_premultiplied_helpers<'a>(
    toks: &'a [Tok<'a>],
    helpers: &[Vec4HelperFn<'a>],
    module_consts: &[ModuleConst<'a>],
    meter: &Meter,
) -> HashMap<&'a str, Vec<usize>> {
    let mut verified: HashMap<&'a str, Vec<usize>> = HashMap::new();
    if helpers.is_empty() {
        return verified;
    }

    for _pass in 0..MAX_HELPER_PASSES {
        meter.charge(1);
        if meter.out() {
            break;
        }
        let mut progressed = false;
        for helper in helpers {
            meter.charge(1);
            if meter.out() {
                return verified;
            }
            if verified.contains_key(helper.fn_name) {
                continue;
            }
            let Some(body_toks) = toks.get(helper.body_start..helper.body_end) else {
                continue;
            };
            if helper_preserves_premultiplied(helper, toks, body_toks, module_consts, &verified, meter) {
                let indices: Vec<usize> = helper
                    .params
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, &(_, is_vec4))| is_vec4.then_some(idx))
                    .collect();
                verified.insert(helper.fn_name, indices);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    verified
}

fn helper_preserves_premultiplied<'a>(
    helper: &Vec4HelperFn<'a>,
    all_toks: &'a [Tok<'a>],
    body_toks: &'a [Tok<'a>],
    module_consts: &[ModuleConst<'a>],
    verified: &HashMap<&'a str, Vec<usize>>,
    meter: &Meter,
) -> bool {
    let mut env = FnEnv::new(verified);
    env.seed_module_consts(all_toks, module_consts, meter);
    env.push_scope();
    for &(param_name, is_vec4) in &helper.params {
        if is_vec4 {
            env.declare_premultiplied_param(param_name);
        } else {
            env.declare_unknown_param(param_name);
        }
    }
    let mut parser = Parser::new(body_toks, meter);
    let mut saw_return = false;
    let mut all_premultiplied = true;
    let mut mode = WalkMode::CheckHelper {
        saw_return: &mut saw_return,
        all_premultiplied: &mut all_premultiplied,
    };
    walk_block(&mut parser, &mut env, false, 0, &mut mode);
    !meter.out() && saw_return && all_premultiplied
}

fn skip_balanced(
    toks: &[Tok<'_>],
    open_idx: usize,
    open: TokKind<'_>,
    close: TokKind<'_>,
    meter: &Meter,
) -> usize {
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < toks.len() {
        meter.charge(1);
        if meter.out() {
            return toks.len();
        }
        match toks.get(i).map(|t| t.kind) {
            Some(k) if k == open => depth = depth.saturating_add(1),
            Some(k) if k == close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i.saturating_add(1);
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    toks.len()
}

fn return_type_is_vec4(ret_toks: &[Tok<'_>]) -> bool {
    let mut saw_arrow = false;
    for (idx, tok) in ret_toks.iter().enumerate() {
        if tok.kind == TokKind::Arrow {
            saw_arrow = true;
            continue;
        }
        if !saw_arrow {
            continue;
        }
        match tok.kind {
            TokKind::Ident("vec4f" | "vec4h") => return true,
            TokKind::Ident("vec4") => {
                if ret_toks
                    .get(idx.saturating_add(1))
                    .is_some_and(|t| t.kind == TokKind::LAngle)
                {
                    return matches!(
                        ret_toks.get(idx.saturating_add(2)).map(|t| t.kind),
                        Some(TokKind::Ident("f32" | "f16"))
                    );
                }
                return true;
            }
            _ => {}
        }
    }
    false
}

fn params_have_nux_paint(param_toks: &[Tok<'_>]) -> bool {
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < param_toks.len() {
        match param_toks.get(i).map(|t| t.kind) {
            Some(TokKind::LParen | TokKind::LAngle) => depth = depth.saturating_add(1),
            Some(TokKind::RParen | TokKind::RAngle) => depth = depth.saturating_sub(1),
            Some(TokKind::Colon) if depth == 0 => {
                if matches!(
                    param_toks.get(i.saturating_add(1)).map(|t| t.kind),
                    Some(TokKind::Ident("NuxPaint"))
                ) {
                    return true;
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    false
}

// ---------------------------------------------------------------------------
// Lexically-scoped Expression AST & Statement Walker
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BindingId(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum UnaryOp {
    Neg,
    Pos,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Num(f64),
    /// Lexically-resolved local `let` / `const` / `var` at an SSA update version
    /// (`0` = right after declaration, `k` = right after `updates[k - 1]`).
    Local(BindingId, u32),
    /// Unbound identifier (function parameter, global uniform, const, builtin).
    Ident(String),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Call {
        name: String,
        args: Vec<Expr>,
        span: (usize, usize),
    },
    Unknown,
}

impl Expr {
    /// Structural equality ignoring call source spans (so two identical
    /// expressions like `abs(v)` and `abs(v)` match as the same value).
    fn same_value(&self, other: &Self, depth: usize, meter: &Meter) -> bool {
        if depth >= MAX_DEPTH || meter.out() {
            return false;
        }
        meter.charge(1);
        let next = depth.saturating_add(1);
        match (self, other) {
            (Self::Num(a), Self::Num(b)) => a.to_bits() == b.to_bits(),
            (Self::Local(a, va), Self::Local(b, vb)) => a == b && va == vb,
            (Self::Ident(a), Self::Ident(b)) => a == b,
            (Self::Field(a, fa), Self::Field(b, fb)) => {
                canonical_field(fa) == canonical_field(fb) && a.same_value(b, next, meter)
            }
            (Self::Index(a, ia), Self::Index(b, ib)) => {
                a.same_value(b, next, meter) && ia.same_value(ib, next, meter)
            }
            (Self::Unary(oa, a), Self::Unary(ob, b)) => oa == ob && a.same_value(b, next, meter),
            (Self::Binary(oa, la, ra), Self::Binary(ob, lb, rb)) => {
                if oa != ob {
                    return false;
                }
                if la.same_value(lb, next, meter) && ra.same_value(rb, next, meter) {
                    return true;
                }
                matches!(oa, BinOp::Add | BinOp::Mul)
                    && la.same_value(rb, next, meter)
                    && ra.same_value(lb, next, meter)
            }
            (
                Self::Call { name: na, args: aa, .. },
                Self::Call { name: nb, args: ab, .. },
            ) => {
                canonical_vec_ctor(na) == canonical_vec_ctor(nb)
                    && aa.len() == ab.len()
                    && aa
                        .iter()
                        .zip(ab.iter())
                        .all(|(x, y)| x.same_value(y, next, meter))
            }
            _ => false,
        }
    }

    fn contains_unknown(&self, depth: usize, meter: &Meter) -> bool {
        if depth >= MAX_DEPTH || meter.out() {
            return true;
        }
        meter.charge(1);
        let next = depth.saturating_add(1);
        match self {
            Self::Unknown => true,
            Self::Num(_) | Self::Local(_, _) | Self::Ident(_) => false,
            Self::Field(e, _) | Self::Unary(_, e) => e.contains_unknown(next, meter),
            Self::Index(a, b) | Self::Binary(_, a, b) => {
                a.contains_unknown(next, meter) || b.contains_unknown(next, meter)
            }
            Self::Call { args, .. } => args.iter().any(|a| a.contains_unknown(next, meter)),
        }
    }
}

fn canonical_field(f: &str) -> &str {
    match f {
        "r" | "x" => "x",
        "g" | "y" => "y",
        "b" | "z" => "z",
        "a" | "w" => "w",
        "rgb" | "xyz" => "xyz",
        "rg" | "xy" => "xy",
        "rgba" | "xyzw" => "xyzw",
        other => other,
    }
}

fn canonical_vec_ctor(name: &str) -> &str {
    match name {
        "vec2f" | "vec2h" => "vec2",
        "vec3f" | "vec3h" => "vec3",
        "vec4f" | "vec4h" => "vec4",
        other => other,
    }
}

fn is_vec4_ctor(name: &str) -> bool {
    matches!(name, "vec4" | "vec4f" | "vec4h")
}

fn is_vec_or_scalar_ctor(name: &str) -> bool {
    matches!(
        name,
        "vec2" | "vec2f" | "vec2h" | "vec3" | "vec3f" | "vec3h" | "vec4" | "vec4f" | "vec4h" | "f32" | "f16"
    )
}

fn is_texture_sample_call(name: &str) -> bool {
    matches!(
        name,
        "textureSample"
            | "textureSampleLevel"
            | "textureSampleBias"
            | "textureSampleGrad"
            | "textureLoad"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldAssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
}

#[derive(Debug, Clone)]
enum VarUpdateKind {
    Assign(Expr),
    AddAssign(Expr),
    SubAssign(Expr),
    MulAssign(Expr),
    DivAssign,
    FieldAssign {
        field: String,
        op: FieldAssignOp,
        rhs: Expr,
        span: (usize, usize),
    },
    Other,
}

#[derive(Debug, Clone)]
struct VarUpdate {
    kind: VarUpdateKind,
    in_branch: bool,
}

#[derive(Debug, Clone)]
struct Binding {
    mutable: bool,
    init: Option<Expr>,
    updates: Vec<VarUpdate>,
    /// `is_premultiplied_at[v]` is `true` iff this binding holds a provably
    /// premultiplied RGBA `vec4` at SSA version `v` (`0` = after `init`,
    /// `k + 1` = after `updates[k]`).
    is_premultiplied_at: Vec<bool>,
}

struct FnEnv<'a, 'h> {
    bindings: Vec<Binding>,
    scopes: Vec<HashMap<&'a str, BindingId>>,
    module_const_scope: HashMap<&'a str, BindingId>,
    premultiplied_helpers: &'h HashMap<&'a str, Vec<usize>>,
}

impl<'a, 'h> FnEnv<'a, 'h> {
    fn new(premultiplied_helpers: &'h HashMap<&'a str, Vec<usize>>) -> Self {
        Self {
            bindings: Vec::new(),
            scopes: vec![HashMap::new()],
            module_const_scope: HashMap::new(),
            premultiplied_helpers,
        }
    }

    fn seed_module_consts(
        &mut self,
        all_toks: &'a [Tok<'a>],
        module_consts: &[ModuleConst<'a>],
        meter: &Meter,
    ) {
        for mc in module_consts {
            meter.charge(1);
            if meter.out() {
                return;
            }
            let Some(expr_toks) = all_toks.get(mc.expr_start..mc.expr_end) else {
                continue;
            };
            let mut parser = Parser::new(expr_toks, meter);
            let init = parser.parse_expr(self, 0);
            let id = self.declare(mc.name, false, Some(init), meter);
            self.module_const_scope.insert(mc.name, id);
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            let _ = self.scopes.pop();
        }
    }

    fn lookup(&self, name: &str) -> Option<BindingId> {
        for scope in self.scopes.iter().rev() {
            if let Some(&id) = scope.get(name) {
                return Some(id);
            }
        }
        None
    }

    fn current_version(&self, id: BindingId) -> u32 {
        self.bindings
            .get(id.0)
            .map_or(0, |b| u32::try_from(b.updates.len()).unwrap_or(u32::MAX))
    }

    fn is_premultiplied_local(&self, id: BindingId, ver: u32) -> bool {
        let idx = usize::try_from(ver).unwrap_or(usize::MAX);
        self.bindings
            .get(id.0)
            .and_then(|b| b.is_premultiplied_at.get(idx))
            .copied()
            .unwrap_or(false)
    }

    fn declare_premultiplied_param(&mut self, name: &'a str) -> BindingId {
        let id = BindingId(self.bindings.len());
        self.bindings.push(Binding {
            mutable: false,
            init: None,
            updates: Vec::new(),
            is_premultiplied_at: vec![true],
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    fn declare_unknown_param(&mut self, name: &'a str) -> BindingId {
        let id = BindingId(self.bindings.len());
        self.bindings.push(Binding {
            mutable: false,
            init: None,
            updates: Vec::new(),
            is_premultiplied_at: vec![false],
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    fn declare_param_arg(&mut self, name: &'a str, arg: Option<Expr>, meter: &Meter) -> BindingId {
        let is_pm = arg
            .as_ref()
            .is_some_and(|e| self.expr_is_premultiplied_vec4(e, 0, meter));
        let id = BindingId(self.bindings.len());
        self.bindings.push(Binding {
            mutable: false,
            init: arg,
            updates: Vec::new(),
            is_premultiplied_at: vec![is_pm],
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    fn declare(
        &mut self,
        name: &'a str,
        mutable: bool,
        init: Option<Expr>,
        meter: &Meter,
    ) -> BindingId {
        let is_pm = match &init {
            Some(e) => self.expr_is_premultiplied_vec4(e, 0, meter),
            None => mutable, // WGSL zero-initializes `var c: vec4f;` -> premultiplied 0.
        };
        let id = BindingId(self.bindings.len());
        self.bindings.push(Binding {
            mutable,
            init,
            updates: Vec::new(),
            is_premultiplied_at: vec![is_pm],
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    fn record_update(
        &mut self,
        id: BindingId,
        kind: VarUpdateKind,
        in_branch: bool,
        meter: &Meter,
    ) {
        let prev_ver = self.current_version(id);
        let prev_pm = self.is_premultiplied_local(id, prev_ver);
        let new_pm = match &kind {
            VarUpdateKind::Assign(e) => {
                if in_branch && !prev_pm {
                    false
                } else {
                    self.expr_is_premultiplied_vec4(e, 0, meter)
                }
            }
            VarUpdateKind::AddAssign(e) => {
                prev_pm && self.expr_is_premultiplied_vec4(e, 0, meter)
            }
            VarUpdateKind::MulAssign(_) | VarUpdateKind::DivAssign => prev_pm,
            VarUpdateKind::FieldAssign { field, op, rhs, .. } => {
                self.field_assign_preserves_premultiplied(
                    id, prev_ver, prev_pm, field, *op, rhs, in_branch, meter,
                )
            }
            VarUpdateKind::SubAssign(_) | VarUpdateKind::Other => false,
        };
        if let Some(binding) = self.bindings.get_mut(id.0) {
            binding.updates.push(VarUpdate { kind, in_branch });
            binding.is_premultiplied_at.push(new_pm);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn field_assign_preserves_premultiplied(
        &self,
        id: BindingId,
        prev_ver: u32,
        prev_pm: bool,
        field: &str,
        op: FieldAssignOp,
        rhs: &Expr,
        in_branch: bool,
        meter: &Meter,
    ) -> bool {
        let touches_alpha = field.bytes().any(|b| matches!(b, b'a' | b'w'));
        let touches_rgb = field
            .bytes()
            .any(|b| matches!(b, b'r' | b'g' | b'b' | b'x' | b'y' | b'z'));
        let cur_alpha = Expr::Field(Box::new(Expr::Local(id, prev_ver)), "a".to_owned());

        if touches_rgb && !touches_alpha {
            if prev_pm {
                match op {
                    FieldAssignOp::MulAssign | FieldAssignOp::DivAssign => return true,
                    FieldAssignOp::Assign
                    | FieldAssignOp::AddAssign
                    | FieldAssignOp::SubAssign => {
                        return expr_vanishes_under_alpha(&cur_alpha, rhs, self, meter);
                    }
                }
            } else if !in_branch && canonical_field(field) == "xyz" {
                match op {
                    FieldAssignOp::Assign | FieldAssignOp::MulAssign => {
                        return expr_vanishes_under_alpha(&cur_alpha, rhs, self, meter);
                    }
                    _ => return false,
                }
            }
            return false;
        }
        if touches_alpha && !touches_rgb {
            return match op {
                FieldAssignOp::Assign if !in_branch => {
                    is_opaque_alpha(rhs, self, meter)
                        || (prev_pm && local_is_zero(id, prev_ver, self, meter))
                }
                FieldAssignOp::AddAssign => {
                    prev_pm && is_non_negative_alpha_summand(rhs, self, 0, meter)
                }
                _ => false,
            };
        }
        // Touches both RGB and alpha (e.g. `.rgba`).
        match op {
            FieldAssignOp::Assign => {
                let rhs_pm = self.expr_is_premultiplied_vec4(rhs, 0, meter);
                if in_branch { prev_pm && rhs_pm } else { rhs_pm }
            }
            FieldAssignOp::MulAssign | FieldAssignOp::DivAssign => prev_pm,
            _ => false,
        }
    }

    fn get(&self, id: BindingId) -> Option<&Binding> {
        self.bindings.get(id.0)
    }

    fn expr_is_premultiplied_vec4(&self, expr: &Expr, depth: usize, meter: &Meter) -> bool {
        if depth >= MAX_DEPTH || meter.out() {
            return false;
        }
        meter.charge(1);
        let next = depth.saturating_add(1);
        match expr {
            Expr::Local(id, ver) => self.is_premultiplied_local(*id, *ver),
            Expr::Call { name, args, .. } if is_texture_sample_call(name) => !args.is_empty(),
            Expr::Call { name, args, .. } if is_vec4_ctor(name) => {
                is_premultiplied_vec4_args(args, self, meter)
            }
            Expr::Call { name, args, .. } if name == "mix" || name == "select" => {
                args.first()
                    .is_some_and(|a| self.expr_is_premultiplied_vec4(a, next, meter))
                    && args
                        .get(1)
                        .is_some_and(|b| self.expr_is_premultiplied_vec4(b, next, meter))
            }
            Expr::Call { name, args, .. } => {
                let Some(vec4_param_indices) = self.premultiplied_helpers.get(name.as_str()) else {
                    return false;
                };
                vec4_param_indices.iter().all(|&idx| {
                    args.get(idx)
                        .is_some_and(|a| self.expr_is_premultiplied_vec4(a, next, meter))
                })
            }
            Expr::Binary(BinOp::Mul | BinOp::Div, lhs, rhs) => {
                self.expr_is_premultiplied_vec4(lhs, next, meter)
                    || self.expr_is_premultiplied_vec4(rhs, next, meter)
            }
            Expr::Binary(BinOp::Add | BinOp::Sub, lhs, rhs) => {
                self.expr_is_premultiplied_vec4(lhs, next, meter)
                    && self.expr_is_premultiplied_vec4(rhs, next, meter)
            }
            _ => false,
        }
    }
}

fn local_is_zero(id: BindingId, ver: u32, env: &FnEnv<'_, '_>, meter: &Meter) -> bool {
    let empty = ZeroEnv::default();
    let mut memo = HashMap::new();
    let mut visiting = HashSet::new();
    local_vanishes(id, ver, &empty, env, &mut memo, &mut visiting, 0, meter)
}

fn expr_vanishes_under_alpha(
    alpha_expr: &Expr,
    rgb_expr: &Expr,
    env: &FnEnv<'_, '_>,
    meter: &Meter,
) -> bool {
    if is_opaque_alpha(alpha_expr, env, meter) {
        return true;
    }
    if meter.out() {
        return false;
    }
    if let Some(a_val) = eval_const_number(alpha_expr, env, 0, meter) {
        if a_val <= 0.0 {
            let empty = ZeroEnv::default();
            let mut memo = HashMap::new();
            let mut visiting = HashSet::new();
            return expr_vanishes(rgb_expr, &empty, env, &mut memo, &mut visiting, 0, meter)
                && !meter.out();
        }
        let mut memo = HashMap::new();
        let mut visiting = HashSet::new();
        return rgb_premultiplied_for_const_alpha(
            rgb_expr,
            a_val,
            env,
            &mut memo,
            &mut visiting,
            0,
            meter,
        ) && !meter.out();
    }
    let cases = decompose_alpha_zero(alpha_expr, env, meter);
    if meter.out() || cases.is_empty() {
        return false;
    }
    for case in &cases {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let mut memo = HashMap::new();
        let mut visiting = HashSet::new();
        if !expr_vanishes(rgb_expr, case, env, &mut memo, &mut visiting, 0, meter) || meter.out() {
            return false;
        }
    }
    true
}

struct Parser<'a, 'm> {
    toks: &'a [Tok<'a>],
    pos: usize,
    meter: &'m Meter,
}

impl<'a, 'm> Parser<'a, 'm> {
    fn new(toks: &'a [Tok<'a>], meter: &'m Meter) -> Self {
        Self { toks, pos: 0, meter }
    }

    fn peek(&self) -> Option<Tok<'a>> {
        self.toks.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<Tok<'a>> {
        self.toks.get(self.pos.saturating_add(offset)).copied()
    }

    fn bump(&mut self) -> Option<Tok<'a>> {
        let tok = self.toks.get(self.pos).copied();
        if tok.is_some() {
            self.pos = self.pos.saturating_add(1);
        }
        tok
    }

    fn eat(&mut self, kind: TokKind<'_>) -> bool {
        if self.peek().is_some_and(|t| t.kind == kind) {
            self.pos = self.pos.saturating_add(1);
            true
        } else {
            false
        }
    }

    fn parse_expr(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        if depth >= MAX_DEPTH || self.meter.out() {
            return Expr::Unknown;
        }
        self.meter.charge(1);
        self.parse_or(env, depth.saturating_add(1))
    }

    fn parse_or(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_and(env, depth);
        while self.eat(TokKind::OrOr) {
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let rhs = self.parse_and(env, depth);
            lhs = Expr::Binary(BinOp::Or, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_and(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_bitor(env, depth);
        while self.eat(TokKind::AndAnd) {
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let rhs = self.parse_bitor(env, depth);
            lhs = Expr::Binary(BinOp::And, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_bitor(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_bitxor(env, depth);
        while self.eat(TokKind::Pipe) {
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let rhs = self.parse_bitxor(env, depth);
            lhs = Expr::Binary(BinOp::BitOr, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_bitxor(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_bitand(env, depth);
        while self.eat(TokKind::Caret) {
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let rhs = self.parse_bitand(env, depth);
            lhs = Expr::Binary(BinOp::BitXor, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_bitand(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_cmp(env, depth);
        while self.eat(TokKind::Amp) {
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let rhs = self.parse_cmp(env, depth);
            lhs = Expr::Binary(BinOp::BitAnd, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_cmp(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_shift(env, depth);
        loop {
            let op = match self.peek().map(|t| t.kind) {
                Some(TokKind::EqEq) => BinOp::Eq,
                Some(TokKind::BangEq) => BinOp::Ne,
                Some(TokKind::LAngle) => BinOp::Lt,
                Some(TokKind::Le) => BinOp::Le,
                Some(TokKind::RAngle) => BinOp::Gt,
                Some(TokKind::Ge) => BinOp::Ge,
                _ => break,
            };
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let _ = self.bump();
            let rhs = self.parse_shift(env, depth);
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_shift(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_add(env, depth);
        loop {
            let op = match self.peek().map(|t| t.kind) {
                Some(TokKind::Shl) => BinOp::Shl,
                Some(TokKind::Shr) => BinOp::Shr,
                _ => break,
            };
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let _ = self.bump();
            let rhs = self.parse_add(env, depth);
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_add(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_mul(env, depth);
        loop {
            let op = match self.peek().map(|t| t.kind) {
                Some(TokKind::Plus) => BinOp::Add,
                Some(TokKind::Minus) => BinOp::Sub,
                _ => break,
            };
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let _ = self.bump();
            let rhs = self.parse_mul(env, depth);
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_mul(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut lhs = self.parse_unary(env, depth);
        loop {
            let op = match self.peek().map(|t| t.kind) {
                Some(TokKind::Star) => BinOp::Mul,
                Some(TokKind::Slash) => BinOp::Div,
                Some(TokKind::Percent) => BinOp::Rem,
                _ => break,
            };
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            let _ = self.bump();
            let rhs = self.parse_unary(env, depth);
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_unary(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        if depth >= MAX_DEPTH || self.meter.out() {
            return Expr::Unknown;
        }
        let op = match self.peek().map(|t| t.kind) {
            Some(TokKind::Minus) => Some(UnaryOp::Neg),
            Some(TokKind::Plus) => Some(UnaryOp::Pos),
            Some(TokKind::Bang) => Some(UnaryOp::Not),
            Some(TokKind::Tilde) => Some(UnaryOp::BitNot),
            _ => None,
        };
        if let Some(op) = op {
            self.meter.charge(1);
            let _ = self.bump();
            let inner = self.parse_unary(env, depth.saturating_add(1));
            return Expr::Unary(op, Box::new(inner));
        }
        self.parse_postfix(env, depth)
    }

    fn parse_postfix(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        let mut expr = self.parse_primary(env, depth);
        loop {
            self.meter.charge(1);
            if self.meter.out() {
                return Expr::Unknown;
            }
            match self.peek().map(|t| t.kind) {
                Some(TokKind::Dot) => {
                    let _ = self.bump();
                    if let Some(Tok { kind: TokKind::Ident(field), .. }) = self.bump() {
                        expr = Expr::Field(Box::new(expr), field.to_owned());
                    } else {
                        return Expr::Unknown;
                    }
                }
                Some(TokKind::LBracket) => {
                    let _ = self.bump();
                    let idx = self.parse_expr(env, depth);
                    let _ = self.eat(TokKind::RBracket);
                    expr = Expr::Index(Box::new(expr), Box::new(idx));
                }
                _ => break,
            }
        }
        expr
    }

    fn parse_primary(&mut self, env: &FnEnv<'a, '_>, depth: usize) -> Expr {
        if depth >= MAX_DEPTH || self.meter.out() {
            return Expr::Unknown;
        }
        let Some(tok) = self.peek() else {
            return Expr::Unknown;
        };
        match tok.kind {
            TokKind::Number(raw) => {
                let _ = self.bump();
                parse_wgsl_number(raw).map_or(Expr::Unknown, Expr::Num)
            }
            TokKind::LParen => {
                let _ = self.bump();
                let inner = self.parse_expr(env, depth);
                if !self.eat(TokKind::RParen) {
                    return Expr::Unknown;
                }
                inner
            }
            TokKind::Ident(name) => {
                let start = tok.start;
                let _ = self.bump();
                // Handle template type constructor arguments like `vec4<f32>(...)` or `array<vec4f, 4>(...)`.
                if is_template_ctor(name) && self.peek().is_some_and(|t| t.kind == TokKind::LAngle) {
                    let saved = self.pos;
                    if self.skip_template_args()
                        && self.peek().is_some_and(|t| t.kind == TokKind::LParen)
                    {
                        return self.parse_call_args(name, start, env, depth);
                    }
                    self.pos = saved;
                }
                if self.peek().is_some_and(|t| t.kind == TokKind::LParen) {
                    return self.parse_call_args(name, start, env, depth);
                }
                if let Some(id) = env.lookup(name) {
                    Expr::Local(id, env.current_version(id))
                } else {
                    Expr::Ident(name.to_owned())
                }
            }
            _ => Expr::Unknown,
        }
    }

    fn skip_template_args(&mut self) -> bool {
        if !self.eat(TokKind::LAngle) {
            return false;
        }
        let mut depth = 1usize;
        while depth > 0 {
            self.meter.charge(1);
            if self.meter.out() {
                return false;
            }
            match self.bump().map(|t| t.kind) {
                Some(TokKind::LAngle) => depth = depth.saturating_add(1),
                Some(TokKind::RAngle) => depth = depth.saturating_sub(1),
                Some(TokKind::Shr) => {
                    // `>>` closes two nested `<...<...>>` template arguments in WGSL.
                    depth = depth.saturating_sub(2);
                }
                Some(TokKind::Semi | TokKind::LBrace | TokKind::RBrace) | None => return false,
                _ => {}
            }
        }
        true
    }

    fn parse_call_args(
        &mut self,
        name: &str,
        start: usize,
        env: &FnEnv<'a, '_>,
        depth: usize,
    ) -> Expr {
        let _ = self.eat(TokKind::LParen);
        let mut args = Vec::new();
        while !self.meter.out() {
            self.meter.charge(1);
            if let Some(tok) = self.peek() {
                if tok.kind == TokKind::RParen {
                    let _ = self.bump();
                    return Expr::Call {
                        name: name.to_owned(),
                        args,
                        span: (start, tok.end),
                    };
                }
            } else {
                return Expr::Unknown;
            }
            let arg = self.parse_expr(env, depth);
            args.push(arg);
            if self.eat(TokKind::Comma) {
                // Allow trailing comma before `)`.
                if let Some(tok) = self.peek()
                    && tok.kind == TokKind::RParen
                {
                    let _ = self.bump();
                    return Expr::Call {
                        name: name.to_owned(),
                        args,
                        span: (start, tok.end),
                    };
                }
            } else if let Some(tok) = self.peek()
                && tok.kind == TokKind::RParen
            {
                let _ = self.bump();
                return Expr::Call {
                    name: name.to_owned(),
                    args,
                    span: (start, tok.end),
                };
            } else {
                return Expr::Unknown;
            }
        }
        Expr::Unknown
    }

    fn skip_until_semi(&mut self) {
        let mut paren = 0usize;
        let mut brace = 0usize;
        while let Some(tok) = self.bump() {
            self.meter.charge(1);
            if self.meter.out() {
                return;
            }
            match tok.kind {
                TokKind::LParen => paren = paren.saturating_add(1),
                TokKind::RParen => paren = paren.saturating_sub(1),
                TokKind::LBrace => brace = brace.saturating_add(1),
                TokKind::RBrace => {
                    if brace == 0 {
                        // Put back closing brace of enclosing block.
                        self.pos = self.pos.saturating_sub(1);
                        return;
                    }
                    brace = brace.saturating_sub(1);
                }
                TokKind::Semi if paren == 0 && brace == 0 => return,
                _ => {}
            }
        }
    }

    fn skip_optional_type_annotation(&mut self) {
        if !self.eat(TokKind::Colon) {
            return;
        }
        let mut angle = 0usize;
        let mut paren = 0usize;
        while let Some(tok) = self.peek() {
            self.meter.charge(1);
            if self.meter.out() {
                return;
            }
            match tok.kind {
                TokKind::LAngle => {
                    angle = angle.saturating_add(1);
                    let _ = self.bump();
                }
                TokKind::RAngle => {
                    angle = angle.saturating_sub(1);
                    let _ = self.bump();
                }
                TokKind::Shr => {
                    angle = angle.saturating_sub(2);
                    let _ = self.bump();
                }
                TokKind::LParen => {
                    paren = paren.saturating_add(1);
                    let _ = self.bump();
                }
                TokKind::RParen => {
                    paren = paren.saturating_sub(1);
                    let _ = self.bump();
                }
                TokKind::Eq | TokKind::Semi | TokKind::LBrace | TokKind::RBrace
                    if angle == 0 && paren == 0 =>
                {
                    return;
                }
                _ => {
                    let _ = self.bump();
                }
            }
        }
    }
}

fn is_template_ctor(name: &str) -> bool {
    matches!(
        name,
        "vec2"
            | "vec3"
            | "vec4"
            | "array"
            | "mat2x2"
            | "mat2x3"
            | "mat2x4"
            | "mat3x2"
            | "mat3x3"
            | "mat3x4"
            | "mat4x2"
            | "mat4x3"
            | "mat4x4"
            | "bitcast"
    )
}

fn parse_wgsl_number(raw: &str) -> Option<f64> {
    if raw.starts_with("0x") || raw.starts_with("0X") {
        let trimmed = raw
            .get(2..)?
            .trim_end_matches(['u', 'U', 'i', 'I', 'f', 'F', 'h', 'H']);
        return u64::from_str_radix(trimmed, 16).ok().map(|v| v as f64);
    }
    let trimmed = raw.trim_end_matches(['f', 'F', 'h', 'H', 'u', 'U', 'i', 'I']);
    trimmed.parse::<f64>().ok().filter(|v| v.is_finite())
}

enum WalkMode<'a, 'b> {
    CheckEntry {
        source: &'a str,
        line_starts: &'b [usize],
        fn_name: &'a str,
        all_toks: &'a [Tok<'a>],
        helpers: &'b HashMap<&'a str, &'b Vec4HelperFn<'a>>,
        override_span: Option<(usize, usize)>,
        call_depth: usize,
        stop_after_first: bool,
        problems: &'b mut Vec<WgslProblem>,
    },
    CheckHelper {
        saw_return: &'b mut bool,
        all_premultiplied: &'b mut bool,
    },
}

impl WalkMode<'_, '_> {
    fn stopped(&self) -> bool {
        match self {
            Self::CheckEntry { stop_after_first, problems, .. } => {
                *stop_after_first && !problems.is_empty()
            }
            Self::CheckHelper { all_premultiplied, .. } => !**all_premultiplied,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_entry_body<'a>(
    source: &'a str,
    line_starts: &[usize],
    fn_name: &'a str,
    all_toks: &'a [Tok<'a>],
    body_toks: &'a [Tok<'a>],
    module_consts: &[ModuleConst<'a>],
    helpers: &HashMap<&'a str, &Vec4HelperFn<'a>>,
    premultiplied_helpers: &HashMap<&'a str, Vec<usize>>,
    meter: &Meter,
    problems: &mut Vec<WgslProblem>,
) {
    let mut env = FnEnv::new(premultiplied_helpers);
    env.seed_module_consts(all_toks, module_consts, meter);
    env.push_scope();
    let mut parser = Parser::new(body_toks, meter);
    let mut mode = WalkMode::CheckEntry {
        source,
        line_starts,
        fn_name,
        all_toks,
        helpers,
        override_span: None,
        call_depth: 0,
        stop_after_first: false,
        problems,
    };
    walk_block(&mut parser, &mut env, false, 0, &mut mode);
}

fn walk_block<'a>(
    parser: &mut Parser<'a, '_>,
    env: &mut FnEnv<'a, '_>,
    in_branch: bool,
    depth: usize,
    mode: &mut WalkMode<'a, '_>,
) {
    if depth >= MAX_DEPTH || parser.meter.out() || mode.stopped() {
        return;
    }
    let next_depth = depth.saturating_add(1);
    while let Some(tok) = parser.peek() {
        parser.meter.charge(1);
        if parser.meter.out() || mode.stopped() {
            return;
        }
        match tok.kind {
            TokKind::RBrace => {
                return;
            }
            TokKind::LBrace => {
                let _ = parser.bump();
                env.push_scope();
                walk_block(parser, env, in_branch, next_depth, mode);
                let _ = parser.eat(TokKind::RBrace);
                env.pop_scope();
            }
            TokKind::Semi => {
                let _ = parser.bump();
            }
            TokKind::Ident("let" | "const") => {
                let _ = parser.bump();
                if let Some(Tok { kind: TokKind::Ident(name), .. }) = parser.bump() {
                    parser.skip_optional_type_annotation();
                    if parser.eat(TokKind::Eq) {
                        let init = parser.parse_expr(env, 0);
                        env.declare(name, false, Some(init), parser.meter);
                    }
                }
                parser.skip_until_semi();
            }
            TokKind::Ident("var") => {
                let _ = parser.bump();
                // Optional address space `var<function>`.
                if parser.peek().is_some_and(|t| t.kind == TokKind::LAngle) {
                    let _ = parser.skip_template_args();
                }
                if let Some(Tok { kind: TokKind::Ident(name), .. }) = parser.bump() {
                    parser.skip_optional_type_annotation();
                    let init = if parser.eat(TokKind::Eq) {
                        Some(parser.parse_expr(env, 0))
                    } else {
                        None
                    };
                    env.declare(name, true, init, parser.meter);
                }
                parser.skip_until_semi();
            }
            TokKind::Ident("return") => {
                let _ = parser.bump();
                if parser.eat(TokKind::Semi) {
                    continue;
                }
                let expr = parser.parse_expr(env, 0);
                parser.skip_until_semi();
                match mode {
                    WalkMode::CheckEntry {
                        source,
                        line_starts,
                        fn_name,
                        all_toks,
                        helpers,
                        override_span,
                        call_depth,
                        problems,
                        ..
                    } => {
                        check_returned_expr(
                            source,
                            line_starts,
                            fn_name,
                            all_toks,
                            helpers,
                            *override_span,
                            *call_depth,
                            &expr,
                            env,
                            parser.meter,
                            0,
                            problems,
                        );
                    }
                    WalkMode::CheckHelper { saw_return, all_premultiplied } => {
                        **saw_return = true;
                        if !env.expr_is_premultiplied_vec4(&expr, 0, parser.meter) {
                            **all_premultiplied = false;
                            return;
                        }
                    }
                }
            }
            TokKind::Ident("if" | "while" | "switch") => {
                let _ = parser.bump();
                skip_control_header(parser);
                if parser.eat(TokKind::LBrace) {
                    env.push_scope();
                    walk_block(parser, env, true, next_depth, mode);
                    let _ = parser.eat(TokKind::RBrace);
                    env.pop_scope();
                }
            }
            TokKind::Ident("else") => {
                let _ = parser.bump();
                if parser.peek().is_some_and(|t| t.kind == TokKind::Ident("if")) {
                    // Let next iteration handle `if`.
                    continue;
                }
                if parser.eat(TokKind::LBrace) {
                    env.push_scope();
                    walk_block(parser, env, true, next_depth, mode);
                    let _ = parser.eat(TokKind::RBrace);
                    env.pop_scope();
                }
            }
            TokKind::Ident("for") => {
                let _ = parser.bump();
                if parser.peek().is_some_and(|t| t.kind == TokKind::LParen) {
                    let after = skip_balanced(
                        parser.toks,
                        parser.pos,
                        TokKind::LParen,
                        TokKind::RParen,
                        parser.meter,
                    );
                    parser.pos = after;
                }
                if parser.eat(TokKind::LBrace) {
                    env.push_scope();
                    walk_block(parser, env, true, next_depth, mode);
                    let _ = parser.eat(TokKind::RBrace);
                    env.pop_scope();
                }
            }
            TokKind::Ident("loop" | "continuing") => {
                let _ = parser.bump();
                if parser.eat(TokKind::LBrace) {
                    env.push_scope();
                    walk_block(parser, env, true, next_depth, mode);
                    let _ = parser.eat(TokKind::RBrace);
                    env.pop_scope();
                }
            }
            TokKind::Ident("case" | "default") => {
                // Inside `switch { case 0: { ... } default: { ... } }`: skip to `:` or `{`.
                let _ = parser.bump();
                while let Some(t) = parser.peek() {
                    parser.meter.charge(1);
                    if parser.meter.out() {
                        return;
                    }
                    if t.kind == TokKind::Colon {
                        let _ = parser.bump();
                        break;
                    }
                    if t.kind == TokKind::LBrace || t.kind == TokKind::RBrace {
                        break;
                    }
                    let _ = parser.bump();
                }
            }
            TokKind::Ident(lhs_name) => {
                // Check for assignment `x = ...;`, `x += ...;`, `x.rgb = ...;`, etc.
                let next_kind = parser.peek_at(1).map(|t| t.kind);
                if matches!(
                    next_kind,
                    Some(
                        TokKind::Eq
                            | TokKind::PlusEq
                            | TokKind::MinusEq
                            | TokKind::StarEq
                            | TokKind::SlashEq
                    )
                ) {
                    let _ = parser.bump();
                    let op = parser.bump().map(|t| t.kind);
                    let rhs = parser.parse_expr(env, 0);
                    parser.skip_until_semi();
                    if let Some(id) = env.lookup(lhs_name) {
                        let kind = match op {
                            Some(TokKind::Eq) => VarUpdateKind::Assign(rhs),
                            Some(TokKind::PlusEq) => VarUpdateKind::AddAssign(rhs),
                            Some(TokKind::MinusEq) => VarUpdateKind::SubAssign(rhs),
                            Some(TokKind::StarEq) => VarUpdateKind::MulAssign(rhs),
                            Some(TokKind::SlashEq) => VarUpdateKind::DivAssign,
                            _ => VarUpdateKind::Other,
                        };
                        env.record_update(id, kind, in_branch, parser.meter);
                    }
                } else if next_kind == Some(TokKind::Dot) {
                    let stmt_start = tok.start;
                    let _ = parser.bump();
                    // Walk `.field` chain looking for an assignment operator.
                    let mut saw_assign = None;
                    let mut last_field = String::new();
                    while let Some(t) = parser.peek() {
                        parser.meter.charge(1);
                        if parser.meter.out() {
                            return;
                        }
                        match t.kind {
                            TokKind::Dot => {
                                let _ = parser.bump();
                            }
                            TokKind::Ident(f) => {
                                last_field = f.to_owned();
                                let _ = parser.bump();
                            }
                            TokKind::Eq
                            | TokKind::PlusEq
                            | TokKind::MinusEq
                            | TokKind::StarEq
                            | TokKind::SlashEq => {
                                saw_assign = Some(t.kind);
                                let _ = parser.bump();
                                break;
                            }
                            _ => break,
                        }
                    }
                    if let Some(op_tok) = saw_assign {
                        let rhs = parser.parse_expr(env, 0);
                        let stmt_end = parser
                            .pos
                            .checked_sub(1)
                            .and_then(|idx| parser.toks.get(idx))
                            .map_or(tok.end, |t| t.end);
                        parser.skip_until_semi();
                        if let Some(id) = env.lookup(lhs_name) {
                            let op = match op_tok {
                                TokKind::Eq => FieldAssignOp::Assign,
                                TokKind::PlusEq => FieldAssignOp::AddAssign,
                                TokKind::MinusEq => FieldAssignOp::SubAssign,
                                TokKind::StarEq => FieldAssignOp::MulAssign,
                                _ => FieldAssignOp::DivAssign,
                            };
                            env.record_update(
                                id,
                                VarUpdateKind::FieldAssign {
                                    field: last_field,
                                    op,
                                    rhs,
                                    span: (stmt_start, stmt_end),
                                },
                                in_branch,
                                parser.meter,
                            );
                        }
                    } else {
                        parser.skip_until_semi();
                    }
                } else {
                    parser.skip_until_semi();
                }
            }
            _ => {
                parser.skip_until_semi();
            }
        }
    }
}

/// Skips an `if` / `while` / `switch` condition expression up to its opening `{`.
fn skip_control_header(parser: &mut Parser<'_, '_>) {
    let mut paren = 0usize;
    while let Some(tok) = parser.peek() {
        parser.meter.charge(1);
        if parser.meter.out() {
            return;
        }
        match tok.kind {
            TokKind::LParen => {
                paren = paren.saturating_add(1);
                let _ = parser.bump();
            }
            TokKind::RParen => {
                paren = paren.saturating_sub(1);
                let _ = parser.bump();
            }
            TokKind::LBrace if paren == 0 => return,
            TokKind::RBrace if paren == 0 => return,
            TokKind::Semi if paren == 0 => return,
            _ => {
                let _ = parser.bump();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Premultiplied-Alpha Invariant Checker (Zero-at-Alpha-Zero Analysis)
// ---------------------------------------------------------------------------

fn push_refusal(
    source: &str,
    line_starts: &[usize],
    fn_name: &str,
    span: (usize, usize),
    meter: &Meter,
    problems: &mut Vec<WgslProblem>,
) {
    let raw_snippet = source.get(span.0..span.1).unwrap_or("vec4(...)");
    let snippet = collapse_ws(raw_snippet, meter);
    problems.push(WgslProblem::NonPremultipliedAlpha {
        span: byte_span(source, line_starts, span.0, span.1),
        fn_name: fn_name.to_owned(),
        snippet,
    });
}

#[allow(clippy::too_many_arguments)]
fn check_returned_expr<'a>(
    source: &'a str,
    line_starts: &[usize],
    fn_name: &'a str,
    all_toks: &'a [Tok<'a>],
    helpers: &HashMap<&'a str, &Vec4HelperFn<'a>>,
    override_span: Option<(usize, usize)>,
    call_depth: usize,
    expr: &Expr,
    env: &mut FnEnv<'a, '_>,
    meter: &Meter,
    depth: usize,
    problems: &mut Vec<WgslProblem>,
) {
    if depth >= MAX_DEPTH || meter.out() {
        return;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match expr {
        Expr::Call { name, args, span } if is_vec4_ctor(name) => {
            if !is_premultiplied_vec4_args(args, env, meter) && !meter.out() {
                push_refusal(
                    source,
                    line_starts,
                    fn_name,
                    override_span.unwrap_or(*span),
                    meter,
                    problems,
                );
            }
        }
        Expr::Call { name, args, .. } if name == "select" || name == "mix" => {
            if let Some(a) = args.first() {
                check_returned_expr(
                    source,
                    line_starts,
                    fn_name,
                    all_toks,
                    helpers,
                    override_span,
                    call_depth,
                    a,
                    env,
                    meter,
                    next,
                    problems,
                );
            }
            if let Some(b) = args.get(1) {
                check_returned_expr(
                    source,
                    line_starts,
                    fn_name,
                    all_toks,
                    helpers,
                    override_span,
                    call_depth,
                    b,
                    env,
                    meter,
                    next,
                    problems,
                );
            }
        }
        Expr::Call { name, args, span } => {
            // If this call targets a same-file `vec4` helper that was NOT already
            // certified premultiplied for these arguments, evaluate the helper's
            // body with the caller's actual argument expressions in an isolated
            // lexical scope and attribute any refusal to the call site span.
            if env.expr_is_premultiplied_vec4(expr, 0, meter) {
                return;
            }
            if call_depth >= MAX_HELPER_CALL_DEPTH {
                return;
            }
            let Some(&helper) = helpers.get(name.as_str()) else {
                return;
            };
            let Some(body_toks) = all_toks.get(helper.body_start..helper.body_end) else {
                return;
            };
            let saved_scopes = std::mem::replace(
                &mut env.scopes,
                vec![env.module_const_scope.clone(), HashMap::new()],
            );
            for (idx, &(param_name, _)) in helper.params.iter().enumerate() {
                env.declare_param_arg(param_name, args.get(idx).cloned(), meter);
            }
            let mut helper_problems = Vec::new();
            let mut parser = Parser::new(body_toks, meter);
            let mut mode = WalkMode::CheckEntry {
                source,
                line_starts,
                fn_name,
                all_toks,
                helpers,
                override_span: Some(override_span.unwrap_or(*span)),
                call_depth: call_depth.saturating_add(1),
                stop_after_first: true,
                problems: &mut helper_problems,
            };
            walk_block(&mut parser, env, false, 0, &mut mode);
            env.scopes = saved_scopes;
            problems.extend(helper_problems);
        }
        Expr::Binary(BinOp::Add | BinOp::Mul, lhs, rhs) => {
            check_returned_expr(
                source,
                line_starts,
                fn_name,
                all_toks,
                helpers,
                override_span,
                call_depth,
                lhs,
                env,
                meter,
                next,
                problems,
            );
            check_returned_expr(
                source,
                line_starts,
                fn_name,
                all_toks,
                helpers,
                override_span,
                call_depth,
                rhs,
                env,
                meter,
                next,
                problems,
            );
        }
        Expr::Local(id, ver) => {
            if env.is_premultiplied_local(*id, *ver) {
                return;
            }
            let Some(binding) = env.get(*id).cloned() else {
                return;
            };
            let ver_idx = usize::try_from(*ver).unwrap_or(binding.updates.len());
            let active_updates = binding
                .updates
                .get(..ver_idx.min(binding.updates.len()))
                .unwrap_or(&[]);

            if !binding.mutable || active_updates.is_empty() {
                if let Some(init) = &binding.init {
                    check_returned_expr(
                        source,
                        line_starts,
                        fn_name,
                        all_toks,
                        helpers,
                        override_span,
                        call_depth,
                        init,
                        env,
                        meter,
                        next,
                        problems,
                    );
                }
                return;
            }

            // Find the last unconditional whole-value assignment before `ver`:
            // anything before it is overwritten and cannot reach this `return`.
            let last_uncond_assign = active_updates.iter().rposition(|u| {
                !u.in_branch && matches!(u.kind, VarUpdateKind::Assign(_))
            });
            let start_idx = last_uncond_assign.unwrap_or(0);

            let mut current_ok = false;
            if last_uncond_assign.is_none() {
                if binding.is_premultiplied_at.first().copied().unwrap_or(false) {
                    current_ok = true;
                } else if let Some(init) = &binding.init {
                    let before_len = problems.len();
                    check_returned_expr(
                        source,
                        line_starts,
                        fn_name,
                        all_toks,
                        helpers,
                        override_span,
                        call_depth,
                        init,
                        env,
                        meter,
                        next,
                        problems,
                    );
                    if problems.len() == before_len
                        && matches!(
                            init,
                            Expr::Call { name, .. }
                                if is_vec4_ctor(name) || helpers.contains_key(name.as_str())
                        )
                    {
                        current_ok = true;
                    }
                }
            }

            for (offset, upd) in active_updates
                .get(start_idx..)
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                meter.charge(1);
                if meter.out() {
                    return;
                }
                let u_idx = start_idx.saturating_add(offset);
                let after_pm = binding
                    .is_premultiplied_at
                    .get(u_idx.saturating_add(1))
                    .copied()
                    .unwrap_or(false);
                if after_pm {
                    current_ok = true;
                    continue;
                }
                let before_pm = current_ok
                    || binding
                        .is_premultiplied_at
                        .get(u_idx)
                        .copied()
                        .unwrap_or(false);
                match &upd.kind {
                    VarUpdateKind::Assign(rhs) => {
                        let before_len = problems.len();
                        check_returned_expr(
                            source,
                            line_starts,
                            fn_name,
                            all_toks,
                            helpers,
                            override_span,
                            call_depth,
                            rhs,
                            env,
                            meter,
                            next,
                            problems,
                        );
                        let rhs_ok = problems.len() == before_len
                            && matches!(
                                rhs,
                                Expr::Call { name, .. }
                                    if is_vec4_ctor(name) || helpers.contains_key(name.as_str())
                            );
                        current_ok = if upd.in_branch { before_pm && rhs_ok } else { rhs_ok };
                    }
                    VarUpdateKind::FieldAssign { field, op, rhs, span } if before_pm => {
                        let prev_ver = u32::try_from(u_idx).unwrap_or(u32::MAX);
                        let saved_pm = env
                            .bindings
                            .get(id.0)
                            .and_then(|b| b.is_premultiplied_at.get(u_idx))
                            .copied();
                        if let Some(slot) = env
                            .bindings
                            .get_mut(id.0)
                            .and_then(|b| b.is_premultiplied_at.get_mut(u_idx))
                        {
                            *slot = true;
                        }
                        let preserved = env.field_assign_preserves_premultiplied(
                            *id,
                            prev_ver,
                            true,
                            field,
                            *op,
                            rhs,
                            upd.in_branch,
                            meter,
                        );
                        if let (Some(prev), Some(slot)) = (
                            saved_pm,
                            env.bindings
                                .get_mut(id.0)
                                .and_then(|b| b.is_premultiplied_at.get_mut(u_idx)),
                        ) {
                            *slot = prev;
                        }
                        if preserved {
                            current_ok = true;
                        } else {
                            push_refusal(
                                source,
                                line_starts,
                                fn_name,
                                override_span.unwrap_or(*span),
                                meter,
                                problems,
                            );
                            current_ok = false;
                        }
                    }
                    VarUpdateKind::MulAssign(_) | VarUpdateKind::DivAssign => {
                        current_ok = before_pm;
                    }
                    _ => {
                        current_ok = false;
                    }
                }
            }
        }
        _ => {}
    }
}

fn collapse_ws(s: &str, meter: &Meter) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        meter.charge(1);
        if meter.out() {
            break;
        }
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_owned()
}

/// Checks whether a `vec4(...)` constructor's arguments satisfy premultiplied alpha.
fn is_premultiplied_vec4_args(args: &[Expr], env: &FnEnv<'_, '_>, meter: &Meter) -> bool {
    if args.len() <= 1 {
        // `vec4()` (zero) or `vec4(x)` (splat: rgb == a) are always premultiplied.
        return true;
    }

    // Extract `(rgb_args, alpha_expr)`. Handle rare `vec4(rg, vec2(b, a))` form cleanly.
    let mut owned_rgb: Vec<&Expr> = Vec::new();
    let alpha_expr: &Expr;
    if args.len() == 2
        && let Some(first) = args.first()
        && let Some(second) = args.get(1)
    {
        if let Expr::Call { name, args: inner_args, .. } = second
            && matches!(name.as_str(), "vec2" | "vec2f" | "vec2h")
            && inner_args.len() == 2
            && let Some(b_arg) = inner_args.first()
            && let Some(a_arg) = inner_args.get(1)
        {
            owned_rgb.push(first);
            owned_rgb.push(b_arg);
            alpha_expr = a_arg;
        } else {
            owned_rgb.push(first);
            alpha_expr = second;
        }
    } else {
        let Some((last, rest)) = args.split_last() else {
            return true;
        };
        owned_rgb.extend(rest.iter());
        alpha_expr = last;
    }

    // Fail closed on unparsed/malformed expressions (Naga handles syntax errors).
    if alpha_expr.contains_unknown(0, meter)
        || owned_rgb.iter().any(|e| e.contains_unknown(0, meter))
    {
        return true;
    }

    // Opaque alpha (`>= 1.0`) is always valid premultiplied alpha.
    if is_opaque_alpha(alpha_expr, env, meter) || meter.out() {
        return true;
    }

    // Constant literal alpha `< 1.0` (e.g. `0.0` or `0.5`).
    if let Some(a_val) = eval_const_number(alpha_expr, env, 0, meter) {
        if meter.out() {
            return true;
        }
        if a_val <= 0.0 {
            let empty = ZeroEnv::default();
            let mut memo = HashMap::new();
            let ok = owned_rgb.iter().all(|rgb| {
                let mut visiting = HashSet::new();
                expr_vanishes(rgb, &empty, env, &mut memo, &mut visiting, 0, meter)
            });
            return meter.out() || ok;
        }
        let mut memo = HashMap::new();
        let ok = owned_rgb.iter().all(|rgb| {
            let mut visiting = HashSet::new();
            rgb_premultiplied_for_const_alpha(rgb, a_val, env, &mut memo, &mut visiting, 0, meter)
        });
        return meter.out() || ok;
    }
    if meter.out() {
        return true;
    }

    // General symbolic alpha: decompose `alpha_expr == 0` into disjunctive cases
    // and verify every RGB argument vanishes in EVERY case.
    let cases = decompose_alpha_zero(alpha_expr, env, meter);
    if meter.out() {
        return true;
    }
    if cases.is_empty() {
        return true;
    }
    for case in &cases {
        meter.charge(1);
        if meter.out() {
            return true;
        }
        let mut memo = HashMap::new();
        for rgb in &owned_rgb {
            let mut visiting = HashSet::new();
            if !expr_vanishes(rgb, case, env, &mut memo, &mut visiting, 0, meter) {
                return meter.out();
            }
        }
    }
    true
}

/// Returns the single defining expression of `Local(id, ver)` when `ver` is
/// either unmutated (`0`) or the result of an unconditional whole-value
/// assignment at `ver - 1`.
fn exact_local_expr<'e>(id: BindingId, ver: u32, env: &'e FnEnv<'_, '_>) -> Option<&'e Expr> {
    let binding = env.get(id)?;
    let ver_idx = usize::try_from(ver).ok()?;
    if ver_idx == 0 {
        return binding.init.as_ref();
    }
    match binding.updates.get(ver_idx.checked_sub(1)?) {
        Some(VarUpdate { kind: VarUpdateKind::Assign(rhs), in_branch: false }) => Some(rhs),
        _ => None,
    }
}

/// Extracts the alpha expression of a local `vec4` at `(id, ver)` by walking
/// backward through RGB-only field writes until hitting an alpha write, whole
/// `vec4(...)` assignment, or declaration initializer.
fn extract_local_alpha_expr(
    id: BindingId,
    ver: u32,
    env: &FnEnv<'_, '_>,
    meter: &Meter,
) -> Option<Expr> {
    let binding = env.get(id)?;
    let mut cur = usize::try_from(ver).ok()?.min(binding.updates.len());
    while cur > 0 {
        meter.charge(1);
        if meter.out() {
            return None;
        }
        let upd = binding.updates.get(cur.saturating_sub(1))?;
        match &upd.kind {
            VarUpdateKind::FieldAssign { field, op, rhs, .. } => {
                let touches_alpha = field.bytes().any(|b| matches!(b, b'a' | b'w'));
                if !touches_alpha {
                    // RGB-only write leaves alpha unchanged; keep walking back.
                    cur = cur.saturating_sub(1);
                    continue;
                }
                if !upd.in_branch
                    && *op == FieldAssignOp::Assign
                    && matches!(field.as_str(), "a" | "w")
                {
                    return Some(rhs.clone());
                }
                return None;
            }
            VarUpdateKind::Assign(rhs) if !upd.in_branch => {
                return extract_vec4_ctor_alpha(rhs, env, meter);
            }
            _ => return None,
        }
    }
    match &binding.init {
        Some(init) => extract_vec4_ctor_alpha(init, env, meter),
        None if binding.mutable => Some(Expr::Num(0.0)),
        None => None,
    }
}

fn is_definite_vec_of_width(
    expr: &Expr,
    width: usize,
    env: &FnEnv<'_, '_>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match expr {
        Expr::Local(id, ver) => exact_local_expr(*id, *ver, env)
            .is_some_and(|def| is_definite_vec_of_width(def, width, env, next, meter)),
        Expr::Call { name, args, .. } => {
            let ctor_match = match width {
                2 => matches!(name.as_str(), "vec2" | "vec2f" | "vec2h"),
                3 => matches!(name.as_str(), "vec3" | "vec3f" | "vec3h"),
                _ => false,
            };
            if ctor_match {
                return true;
            }
            matches!(name.as_str(), "mix" | "clamp" | "min" | "max" | "select" | "saturate" | "abs")
                && args
                    .first()
                    .is_some_and(|a| is_definite_vec_of_width(a, width, env, next, meter))
        }
        Expr::Field(_, field) => is_color_swizzle(field) && field.len() == width,
        Expr::Unary(UnaryOp::Neg | UnaryOp::Pos, inner) => {
            is_definite_vec_of_width(inner, width, env, next, meter)
        }
        Expr::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div, lhs, rhs) => {
            is_definite_vec_of_width(lhs, width, env, next, meter)
                || is_definite_vec_of_width(rhs, width, env, next, meter)
        }
        _ => false,
    }
}

fn extract_vec4_ctor_alpha(expr: &Expr, env: &FnEnv<'_, '_>, meter: &Meter) -> Option<Expr> {
    if let Expr::Call { name, args, .. } = expr
        && is_vec4_ctor(name.as_str())
    {
        return match args.len() {
            0 => Some(Expr::Num(0.0)),
            1 => match args.first()? {
                // Only extract a scalar splat literal; `vec4(v)` where `v` is a
                // vector must not treat the entire vector as the alpha scalar.
                Expr::Num(v) => Some(Expr::Num(*v)),
                _ => None,
            },
            2 => {
                let first = args.first()?;
                let second = args.get(1)?;
                if let Expr::Call { name: inner_name, args: inner_args, .. } = second
                    && matches!(inner_name.as_str(), "vec2" | "vec2f" | "vec2h")
                {
                    return (inner_args.len() == 2)
                        .then(|| inner_args.get(1).cloned())
                        .flatten();
                }
                if matches!(second, Expr::Num(_))
                    || is_definite_vec_of_width(first, 3, env, 0, meter)
                {
                    Some(second.clone())
                } else {
                    None
                }
            }
            3 => {
                let last = args.get(2)?;
                if matches!(last, Expr::Num(_))
                    || args
                        .first()
                        .is_some_and(|a| is_definite_vec_of_width(a, 2, env, 0, meter))
                    || args
                        .get(1)
                        .is_some_and(|b| is_definite_vec_of_width(b, 2, env, 0, meter))
                {
                    Some(last.clone())
                } else {
                    None
                }
            }
            4 => args.get(3).cloned(),
            _ => None,
        };
    }
    None
}

fn is_opaque_alpha(expr: &Expr, env: &FnEnv<'_, '_>, meter: &Meter) -> bool {
    let mut memo = HashMap::new();
    is_opaque_alpha_memo(expr, env, &mut memo, 0, meter)
}

fn is_opaque_alpha_memo(
    expr: &Expr,
    env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match expr {
        Expr::Num(v) => *v >= 1.0,
        Expr::Local(id, ver) => {
            let key = (*id, *ver);
            if let Some(&cached) = memo.get(&key) {
                return cached;
            }
            let res = exact_local_expr(*id, *ver, env)
                .is_some_and(|def| is_opaque_alpha_memo(def, env, memo, next, meter));
            if !meter.out() {
                memo.insert(key, res);
            }
            res
        }
        Expr::Field(base, field) if matches!(field.as_str(), "a" | "w") => {
            let Expr::Local(id, ver) = base.as_ref() else {
                return false;
            };
            extract_local_alpha_expr(*id, *ver, env, meter)
                .is_some_and(|a| is_opaque_alpha_memo(&a, env, memo, next, meter))
        }
        Expr::Call { name, args, .. } if name == "max" => args
            .iter()
            .any(|a| is_opaque_alpha_memo(a, env, memo, next, meter)),
        Expr::Call { name, args, .. } if name == "clamp" => args
            .get(1)
            .is_some_and(|lo| is_opaque_alpha_memo(lo, env, memo, next, meter)),
        _ => false,
    }
}

fn eval_const_number(expr: &Expr, env: &FnEnv<'_, '_>, depth: usize, meter: &Meter) -> Option<f64> {
    if depth >= MAX_DEPTH || meter.out() {
        return None;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match expr {
        Expr::Num(v) => Some(*v),
        Expr::Unary(UnaryOp::Neg, inner) => eval_const_number(inner, env, next, meter).map(|v| -v),
        Expr::Unary(UnaryOp::Pos, inner) => eval_const_number(inner, env, next, meter),
        Expr::Local(id, ver) => exact_local_expr(*id, *ver, env)
            .and_then(|def| eval_const_number(def, env, next, meter)),
        Expr::Field(base, field) if matches!(field.as_str(), "a" | "w") => {
            let Expr::Local(id, ver) = base.as_ref() else {
                return None;
            };
            extract_local_alpha_expr(*id, *ver, env, meter)
                .and_then(|a| eval_const_number(&a, env, next, meter))
        }
        _ => None,
    }
}

/// Checks whether `rgb` is valid when `alpha` is a known positive constant `< 1.0`.
#[allow(clippy::too_many_arguments)]
fn rgb_premultiplied_for_const_alpha(
    rgb: &Expr,
    a_val: f64,
    env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    visiting: &mut HashSet<(BindingId, u32)>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match rgb {
        Expr::Num(v) => *v >= 0.0 && *v <= a_val + 1e-6,
        Expr::Local(id, ver) => {
            let key = (*id, *ver);
            if let Some(&cached) = memo.get(&key) {
                return cached;
            }
            if !visiting.insert(key) {
                return false;
            }
            let res = local_premultiplied_for_const_alpha(
                *id, *ver, a_val, env, memo, visiting, next, meter,
            );
            visiting.remove(&key);
            res
        }
        Expr::Field(base, field) => {
            if let Expr::Local(id, ver) = base.as_ref()
                && env.is_premultiplied_local(*id, *ver)
                && is_color_swizzle(field)
            {
                let alpha_field = Expr::Field(base.clone(), "a".to_owned());
                if let Some(src_alpha) = eval_const_number(&alpha_field, env, next, meter) {
                    return src_alpha >= 0.0 && src_alpha <= a_val + 1e-6;
                }
            }
            false
        }
        Expr::Binary(BinOp::Mul, lhs, rhs) => {
            expr_equals_const_factor(lhs, a_val, env, next, meter)
                || expr_equals_const_factor(rhs, a_val, env, next, meter)
                || rgb_premultiplied_for_const_alpha(lhs, a_val, env, memo, visiting, next, meter)
                || rgb_premultiplied_for_const_alpha(rhs, a_val, env, memo, visiting, next, meter)
        }
        Expr::Call { name, args, .. } if is_vec_or_scalar_ctor(name) => {
            args.is_empty()
                || args.iter().all(|a| {
                    rgb_premultiplied_for_const_alpha(a, a_val, env, memo, visiting, next, meter)
                })
        }
        Expr::Call { name, args, .. } if name == "min" => args
            .iter()
            .any(|a| expr_equals_const_factor(a, a_val, env, next, meter)),
        Expr::Call { name, args, .. } if name == "clamp" => args
            .get(2)
            .is_some_and(|hi| expr_equals_const_factor(hi, a_val, env, next, meter)),
        Expr::Call { name, args, .. } if name == "mix" || name == "select" => {
            args.first().is_some_and(|a| {
                rgb_premultiplied_for_const_alpha(a, a_val, env, memo, visiting, next, meter)
            }) && args.get(1).is_some_and(|b| {
                rgb_premultiplied_for_const_alpha(b, a_val, env, memo, visiting, next, meter)
            })
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn local_premultiplied_for_const_alpha(
    id: BindingId,
    ver: u32,
    a_val: f64,
    env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    visiting: &mut HashSet<(BindingId, u32)>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if let Some(&cached) = memo.get(&(id, ver)) {
        return cached;
    }
    let Some(binding) = env.get(id) else {
        return false;
    };
    let ver_idx = usize::try_from(ver).unwrap_or(binding.updates.len()).min(binding.updates.len());
    let mut start_v = 0usize;
    let mut ok = false;
    let mut found_cached = false;
    for v in (0..=ver_idx).rev() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let v_u32 = u32::try_from(v).unwrap_or(u32::MAX);
        if let Some(&cached) = memo.get(&(id, v_u32)) {
            start_v = v;
            ok = cached;
            found_cached = true;
            break;
        }
    }
    if !found_cached {
        ok = match &binding.init {
            Some(init) => {
                rgb_premultiplied_for_const_alpha(init, a_val, env, memo, visiting, depth, meter)
            }
            None => binding.mutable,
        };
        if meter.out() {
            return false;
        }
        memo.insert((id, 0), ok);
    }
    if !binding.mutable || start_v >= ver_idx {
        return ok;
    }
    for (offset, upd) in binding
        .updates
        .get(start_v..ver_idx)
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let next_v = start_v.saturating_add(offset).saturating_add(1);
        match &upd.kind {
            VarUpdateKind::Assign(rhs) => {
                if upd.in_branch && !ok {
                    ok = false;
                } else {
                    let rhs_ok = rgb_premultiplied_for_const_alpha(
                        rhs, a_val, env, memo, visiting, depth, meter,
                    );
                    ok = if upd.in_branch { ok && rhs_ok } else { rhs_ok };
                }
            }
            VarUpdateKind::MulAssign(rhs) => {
                if !upd.in_branch && !ok {
                    ok = expr_equals_const_factor(rhs, a_val, env, depth, meter)
                        || rgb_premultiplied_for_const_alpha(
                            rhs, a_val, env, memo, visiting, depth, meter,
                        );
                } else if ok {
                    // Multiplying an already-bounded color by a factor > 1 could
                    // exceed `a_val`, but multiplying by a factor in `[0, 1]` preserves it.
                    if let Some(v) = eval_const_number(rhs, env, depth, meter)
                        && (v < 0.0 || v > 1.0 + 1e-6)
                    {
                        ok = false;
                    }
                }
            }
            VarUpdateKind::AddAssign(_)
            | VarUpdateKind::SubAssign(_)
            | VarUpdateKind::DivAssign
            | VarUpdateKind::FieldAssign { .. }
            | VarUpdateKind::Other => {
                ok = false;
            }
        }
        if meter.out() {
            return false;
        }
        let next_v_u32 = u32::try_from(next_v).unwrap_or(u32::MAX);
        memo.insert((id, next_v_u32), ok);
    }
    ok
}

fn expr_equals_const_factor(
    expr: &Expr,
    a_val: f64,
    env: &FnEnv<'_, '_>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    if let Some(v) = eval_const_number(expr, env, next, meter) {
        return (v - a_val).abs() <= 1e-6 || v == 0.0;
    }
    if let Expr::Call { name, args, .. } = expr
        && is_vec_or_scalar_ctor(name)
        && !args.is_empty()
    {
        return args
            .iter()
            .all(|a| expr_equals_const_factor(a, a_val, env, next, meter));
    }
    false
}

/// Conjunction of expressions guaranteed to be `0` in one case of `alpha == 0`.
#[derive(Debug, Clone, Default)]
struct ZeroEnv {
    zero_locals: HashSet<(BindingId, u32)>,
    zero_premultiplied_vec4s: HashSet<(BindingId, u32)>,
    zero_exprs: Vec<Expr>,
}

impl ZeroEnv {
    fn add_expr(&mut self, expr: &Expr, meter: &Meter) {
        if !self.zero_exprs.iter().any(|e| e.same_value(expr, 0, meter)) {
            self.zero_exprs.push(expr.clone());
        }
    }

    fn contains_expr(&self, expr: &Expr, meter: &Meter) -> bool {
        self.zero_exprs.iter().any(|e| e.same_value(expr, 0, meter))
    }
}

/// Decomposes the assumption `alpha_expr == 0` into a bounded disjunction of
/// [`ZeroEnv`] cases.
fn decompose_alpha_zero(alpha_expr: &Expr, env: &FnEnv<'_, '_>, meter: &Meter) -> Vec<ZeroEnv> {
    let mut cases = vec![ZeroEnv::default()];
    let mut case_budget = MAX_ZERO_CASES.saturating_sub(1);
    assume_zero(alpha_expr, env, &mut cases, &mut case_budget, 0, meter);
    cases
}

fn assume_zero(
    expr: &Expr,
    env: &FnEnv<'_, '_>,
    cases: &mut Vec<ZeroEnv>,
    case_budget: &mut usize,
    depth: usize,
    meter: &Meter,
) {
    if depth >= MAX_DEPTH || meter.out() {
        return;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);

    for case in cases.iter_mut() {
        case.add_expr(expr, meter);
    }

    match expr {
        Expr::Num(_) | Expr::Unknown => {}
        Expr::Local(id, ver) => {
            let key = (*id, *ver);
            let mut already_seen = true;
            for case in cases.iter_mut() {
                if case.zero_locals.insert(key) {
                    already_seen = false;
                }
            }
            if already_seen {
                return;
            }
            let Some(binding) = env.get(*id) else {
                return;
            };
            if !binding.mutable || *ver == 0 {
                if let Some(init) = &binding.init {
                    assume_zero(init, env, cases, case_budget, next, meter);
                }
            } else {
                // Mutable accumulator `var a = ...;`: if `a` starts at a
                // non-negative alpha (or was unconditionally assigned one) and
                // only accumulates non-negative contributions (`+= step`,
                // `= mix(a, 1.0, step)`, `= max(a, step)`), then `a == 0`
                // implies its base and every accumulated step vanished.
                assume_mutable_alpha_zero(*id, *ver, binding, env, cases, case_budget, next, meter);
            }
        }
        Expr::Field(base, field) if matches!(field.as_str(), "a" | "w") => {
            if let Expr::Local(id, ver) = base.as_ref() {
                if env.is_premultiplied_local(*id, *ver) {
                    for case in cases.iter_mut() {
                        case.zero_premultiplied_vec4s.insert((*id, *ver));
                    }
                }
                if let Some(alpha_def) = extract_local_alpha_expr(*id, *ver, env, meter) {
                    assume_zero(&alpha_def, env, cases, case_budget, next, meter);
                }
            }
        }
        Expr::Unary(UnaryOp::Neg | UnaryOp::Pos, inner) => {
            assume_zero(inner, env, cases, case_budget, next, meter);
        }
        Expr::Binary(BinOp::Mul, lhs, rhs) => {
            if eval_const_number(lhs, env, next, meter).is_some_and(|v| v != 0.0) {
                assume_zero(rhs, env, cases, case_budget, next, meter);
                return;
            }
            if eval_const_number(rhs, env, next, meter).is_some_and(|v| v != 0.0) {
                assume_zero(lhs, env, cases, case_budget, next, meter);
                return;
            }
            // In Porter-Duff `b + (1.0 - b) * c`, once `b == 0`, `(1.0 - b) == 1.0 != 0`,
            // so `c` MUST be 0 without splitting!
            if is_one_minus_zero(lhs, cases, env, next, meter) {
                assume_zero(rhs, env, cases, case_budget, next, meter);
                return;
            }
            if is_one_minus_zero(rhs, cases, env, next, meter) {
                assume_zero(lhs, env, cases, case_budget, next, meter);
                return;
            }
            if lhs.same_value(rhs, 0, meter) {
                assume_zero(lhs, env, cases, case_budget, next, meter);
                return;
            }
            // Split `lhs * rhs == 0` into `lhs == 0` OR `rhs == 0`, enforcing
            // the shared `case_budget` across all recursive branches.
            if cases.len() <= *case_budget {
                *case_budget = case_budget.saturating_sub(cases.len());
                let mut right_cases = cases.clone();
                assume_zero(lhs, env, cases, case_budget, next, meter);
                assume_zero(rhs, env, &mut right_cases, case_budget, next, meter);
                cases.extend(right_cases);
            }
        }
        Expr::Binary(BinOp::Div, lhs, _rhs) => {
            assume_zero(lhs, env, cases, case_budget, next, meter);
        }
        Expr::Binary(BinOp::Add, lhs, rhs) => {
            // Sum of non-negative alpha terms `x + y == 0` implies `x == 0` AND `y == 0`
            // (skip if either side is a non-zero constant or subtraction that could cancel).
            if is_non_negative_alpha_summand(lhs, env, next, meter)
                && is_non_negative_alpha_summand(rhs, env, next, meter)
            {
                // Process simpler/non-product summand first so `(1 - b)` resolves in `b + (1 - b) * c`.
                if matches!(lhs.as_ref(), Expr::Binary(BinOp::Mul, _, _))
                    && !matches!(rhs.as_ref(), Expr::Binary(BinOp::Mul, _, _))
                {
                    assume_zero(rhs, env, cases, case_budget, next, meter);
                    assume_zero(lhs, env, cases, case_budget, next, meter);
                } else {
                    assume_zero(lhs, env, cases, case_budget, next, meter);
                    assume_zero(rhs, env, cases, case_budget, next, meter);
                }
            }
        }
        Expr::Call { name, args, .. } => match name.as_str() {
            "clamp" => {
                // `clamp(x, 0.0, hi) == 0` implies `x == 0` only when `lo <= 0`,
                // `hi` is a known positive constant (so `hi` itself cannot be 0),
                // and `x` is provably non-negative (so negative `x` cannot clamp to 0).
                if let Some(x) = args.first()
                    && args
                        .get(1)
                        .and_then(|lo| eval_const_number(lo, env, next, meter))
                        .is_some_and(|lo| lo <= 0.0)
                    && args
                        .get(2)
                        .and_then(|hi| eval_const_number(hi, env, next, meter))
                        .is_some_and(|hi| hi > 0.0)
                    && is_provably_non_negative(x, env, meter)
                {
                    assume_zero(x, env, cases, case_budget, next, meter);
                }
            }
            "saturate" => {
                if let Some(x) = args.first()
                    && is_provably_non_negative(x, env, meter)
                {
                    assume_zero(x, env, cases, case_budget, next, meter);
                }
            }
            "abs" | "sqrt" | "pow" => {
                if let Some(x) = args.first() {
                    assume_zero(x, env, cases, case_budget, next, meter);
                }
            }
            "min" if args.len() == 2 => {
                if let (Some(a), Some(b)) = (args.first(), args.get(1)) {
                    if eval_const_number(a, env, next, meter).is_some_and(|v| v > 0.0) {
                        assume_zero(b, env, cases, case_budget, next, meter);
                    } else if eval_const_number(b, env, next, meter).is_some_and(|v| v > 0.0) {
                        assume_zero(a, env, cases, case_budget, next, meter);
                    } else if cases.len() <= *case_budget {
                        *case_budget = case_budget.saturating_sub(cases.len());
                        let mut b_cases = cases.clone();
                        assume_zero(a, env, cases, case_budget, next, meter);
                        assume_zero(b, env, &mut b_cases, case_budget, next, meter);
                        cases.extend(b_cases);
                    }
                }
            }
            "max" if args.len() == 2 => {
                if let (Some(a), Some(b)) = (args.first(), args.get(1)) {
                    if eval_const_number(a, env, next, meter).is_some_and(|v| v == 0.0) {
                        if is_non_negative_alpha_summand(b, env, next, meter) {
                            assume_zero(b, env, cases, case_budget, next, meter);
                        }
                    } else if eval_const_number(b, env, next, meter).is_some_and(|v| v == 0.0) {
                        if is_non_negative_alpha_summand(a, env, next, meter) {
                            assume_zero(a, env, cases, case_budget, next, meter);
                        }
                    } else if is_non_negative_alpha_summand(a, env, next, meter)
                        && is_non_negative_alpha_summand(b, env, next, meter)
                    {
                        assume_zero(a, env, cases, case_budget, next, meter);
                        assume_zero(b, env, cases, case_budget, next, meter);
                    }
                }
            }
            "mix" if args.len() == 3 => {
                // `mix(a, 1.0, t) == 0` -> `a == 0` AND `t == 0`.
                if let (Some(a), Some(b), Some(t)) = (args.first(), args.get(1), args.get(2)) {
                    if is_opaque_alpha(b, env, meter) {
                        assume_zero(a, env, cases, case_budget, next, meter);
                        assume_zero(t, env, cases, case_budget, next, meter);
                    } else if is_opaque_alpha(a, env, meter) {
                        assume_zero(b, env, cases, case_budget, next, meter);
                    }
                }
            }
            "select" if args.len() == 3 => {
                if let (Some(f_branch), Some(t_branch)) = (args.first(), args.get(1))
                    && cases.len() <= *case_budget
                {
                    *case_budget = case_budget.saturating_sub(cases.len());
                    let mut t_cases = cases.clone();
                    assume_zero(f_branch, env, cases, case_budget, next, meter);
                    assume_zero(t_branch, env, &mut t_cases, case_budget, next, meter);
                    cases.extend(t_cases);
                }
            }
            _ => {}
        },
        _ => {}
    }
}

fn is_monotonic_self_assign<'e>(
    id: BindingId,
    prev_ver: u32,
    rhs: &'e Expr,
    env: &FnEnv<'_, '_>,
    depth: usize,
    meter: &Meter,
) -> Option<&'e Expr> {
    match rhs {
        Expr::Call { name, args, .. }
            if name == "mix"
                && args.len() == 3
                && matches!(args.first(), Some(Expr::Local(l, v)) if *l == id && *v == prev_ver)
                && args
                    .get(1)
                    .is_some_and(|hi| is_opaque_alpha(hi, env, meter)) =>
        {
            let t = args.get(2)?;
            if eval_const_number(t, env, depth, meter).is_some_and(|v| v != 0.0) {
                None
            } else {
                Some(t)
            }
        }
        Expr::Binary(BinOp::Add, lhs, rhs_step)
            if matches!(lhs.as_ref(), Expr::Local(l, v) if *l == id && *v == prev_ver)
                && is_non_negative_alpha_summand(rhs_step, env, depth, meter) =>
        {
            Some(rhs_step)
        }
        Expr::Call { name, args, .. }
            if name == "max"
                && args.len() == 2
                && matches!(args.first(), Some(Expr::Local(l, v)) if *l == id && *v == prev_ver)
                && args
                    .get(1)
                    .is_some_and(|other| is_non_negative_alpha_summand(other, env, depth, meter)) =>
        {
            args.get(1)
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn assume_mutable_alpha_zero(
    id: BindingId,
    ver: u32,
    binding: &Binding,
    env: &FnEnv<'_, '_>,
    cases: &mut Vec<ZeroEnv>,
    case_budget: &mut usize,
    depth: usize,
    meter: &Meter,
) {
    let ver_idx = usize::try_from(ver).unwrap_or(binding.updates.len());
    let active_updates = binding
        .updates
        .get(..ver_idx.min(binding.updates.len()))
        .unwrap_or(&[]);

    // Find the last unconditional non-self-accumulating reassignment; anything
    // earlier was completely overwritten before `ver`.
    let mut base_expr: Option<&Expr> = binding.init.as_ref();
    let mut start_idx = 0usize;
    for (u_idx, upd) in active_updates.iter().enumerate() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        let prev_ver = u32::try_from(u_idx).unwrap_or(u32::MAX);
        if !upd.in_branch
            && let VarUpdateKind::Assign(rhs) = &upd.kind
            && is_monotonic_self_assign(id, prev_ver, rhs, env, depth, meter).is_none()
        {
            base_expr = Some(rhs);
            start_idx = u_idx.saturating_add(1);
        }
    }

    // If the last update itself was a plain unconditional reassignment (no
    // subsequent monotonic accumulation), just assume that RHS is zero!
    if start_idx == active_updates.len() {
        if let Some(rhs) = base_expr {
            assume_zero(rhs, env, cases, case_budget, depth, meter);
        }
        return;
    }

    // Otherwise, base must be non-negative and every subsequent update must be
    // a monotonic non-negative accumulation.
    if let Some(base) = base_expr
        && !is_non_negative_alpha_summand(base, env, depth, meter)
    {
        return;
    }

    let mut step_exprs: Vec<&Expr> = Vec::new();
    for (offset, upd) in active_updates
        .get(start_idx..)
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        meter.charge(1);
        if meter.out() {
            return;
        }
        let u_idx = start_idx.saturating_add(offset);
        let prev_ver = u32::try_from(u_idx).unwrap_or(u32::MAX);
        match &upd.kind {
            VarUpdateKind::AddAssign(step)
                if is_non_negative_alpha_summand(step, env, depth, meter) =>
            {
                step_exprs.push(step);
            }
            VarUpdateKind::Assign(rhs) => {
                if let Some(step) = is_monotonic_self_assign(id, prev_ver, rhs, env, depth, meter) {
                    step_exprs.push(step);
                } else {
                    return;
                }
            }
            _ => {
                // Non-monotonic update (arbitrary reassignment / multiplication): bail out cleanly.
                return;
            }
        }
    }

    if let Some(base) = base_expr
        && !matches!(base, Expr::Num(v) if *v == 0.0)
    {
        assume_zero(base, env, cases, case_budget, depth, meter);
    }
    for step in step_exprs {
        assume_zero(step, env, cases, case_budget, depth, meter);
    }
}

fn is_one_minus_zero(
    expr: &Expr,
    cases: &[ZeroEnv],
    env: &FnEnv<'_, '_>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if meter.out() {
        return false;
    }
    meter.charge(1);
    if let Expr::Binary(BinOp::Sub, lhs, rhs) = expr
        && eval_const_number(lhs, env, depth, meter).is_some_and(|v| (v - 1.0).abs() <= 1e-6)
    {
        return !cases.is_empty()
            && cases.iter().all(|c| {
                c.contains_expr(rhs, meter)
                    || matches!(rhs.as_ref(), Expr::Local(id, ver) if c.zero_locals.contains(&(*id, *ver)))
            });
    }
    false
}

fn is_non_negative_alpha_summand(
    expr: &Expr,
    env: &FnEnv<'_, '_>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    if eval_const_number(expr, env, depth, meter).is_some_and(|v| v != 0.0) {
        return false;
    }
    match expr {
        Expr::Unary(UnaryOp::Neg, _) | Expr::Binary(BinOp::Sub, _, _) => false,
        Expr::Binary(BinOp::Add, lhs, rhs) => {
            let next = depth.saturating_add(1);
            is_non_negative_alpha_summand(lhs, env, next, meter)
                && is_non_negative_alpha_summand(rhs, env, next, meter)
        }
        _ => true,
    }
}

fn is_provably_unit_interval_memo(
    expr: &Expr,
    env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match expr {
        Expr::Num(v) => (0.0..=1.0).contains(v),
        Expr::Unary(UnaryOp::Pos, inner) => {
            is_provably_unit_interval_memo(inner, env, memo, next, meter)
        }
        Expr::Local(id, ver) => {
            let key = (*id, *ver);
            if let Some(&cached) = memo.get(&key) {
                return cached;
            }
            let res = exact_local_expr(*id, *ver, env)
                .is_some_and(|def| is_provably_unit_interval_memo(def, env, memo, next, meter));
            if !meter.out() {
                memo.insert(key, res);
            }
            res
        }
        Expr::Field(base, field) if matches!(field.as_str(), "a" | "w") => {
            matches!(base.as_ref(), Expr::Local(id, ver) if env.is_premultiplied_local(*id, *ver))
                || matches!(base.as_ref(), Expr::Call { name, .. } if is_texture_sample_call(name))
        }
        Expr::Binary(BinOp::Mul, lhs, rhs) => {
            is_provably_unit_interval_memo(lhs, env, memo, next, meter)
                && is_provably_unit_interval_memo(rhs, env, memo, next, meter)
        }
        Expr::Binary(BinOp::Sub, lhs, rhs) => {
            eval_const_number(lhs, env, next, meter).is_some_and(|v| (v - 1.0).abs() <= 1e-6)
                && is_provably_unit_interval_memo(rhs, env, memo, next, meter)
        }
        Expr::Call { name, args, .. } => match name.as_str() {
            "smoothstep" | "step" | "saturate" => true,
            "clamp" => {
                args.get(1)
                    .and_then(|lo| eval_const_number(lo, env, next, meter))
                    .is_some_and(|lo| lo >= 0.0)
                    && args
                        .get(2)
                        .and_then(|hi| eval_const_number(hi, env, next, meter))
                        .is_some_and(|hi| hi <= 1.0)
            }
            "min" | "max" | "select" => {
                args.first()
                    .is_some_and(|a| is_provably_unit_interval_memo(a, env, memo, next, meter))
                    && args
                        .get(1)
                        .is_some_and(|b| is_provably_unit_interval_memo(b, env, memo, next, meter))
            }
            "mix" => {
                args.first()
                    .is_some_and(|a| is_provably_unit_interval_memo(a, env, memo, next, meter))
                    && args
                        .get(1)
                        .is_some_and(|b| is_provably_unit_interval_memo(b, env, memo, next, meter))
                    && args
                        .get(2)
                        .is_some_and(|t| is_provably_unit_interval_memo(t, env, memo, next, meter))
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_provably_non_negative(expr: &Expr, env: &FnEnv<'_, '_>, meter: &Meter) -> bool {
    let mut non_neg_memo = HashMap::new();
    let mut unit_memo = HashMap::new();
    is_provably_non_negative_memo(expr, env, &mut non_neg_memo, &mut unit_memo, 0, meter)
}

fn is_provably_non_negative_memo(
    expr: &Expr,
    env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    unit_memo: &mut HashMap<(BindingId, u32), bool>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);
    match expr {
        Expr::Num(v) => *v >= 0.0,
        Expr::Unary(UnaryOp::Pos, inner) => {
            is_provably_non_negative_memo(inner, env, memo, unit_memo, next, meter)
        }
        Expr::Local(id, ver) => {
            let key = (*id, *ver);
            if let Some(&cached) = memo.get(&key) {
                return cached;
            }
            let res = exact_local_expr(*id, *ver, env).is_some_and(|def| {
                is_provably_non_negative_memo(def, env, memo, unit_memo, next, meter)
            });
            if !meter.out() {
                memo.insert(key, res);
            }
            res
        }
        Expr::Field(base, field) if matches!(field.as_str(), "a" | "w") => {
            matches!(base.as_ref(), Expr::Local(id, ver) if env.is_premultiplied_local(*id, *ver))
                || matches!(base.as_ref(), Expr::Call { name, .. } if is_texture_sample_call(name))
        }
        Expr::Binary(BinOp::Add | BinOp::Mul | BinOp::Div, lhs, rhs) => {
            (is_provably_non_negative_memo(lhs, env, memo, unit_memo, next, meter)
                && is_provably_non_negative_memo(rhs, env, memo, unit_memo, next, meter))
                || (matches!(expr, Expr::Binary(BinOp::Mul, _, _))
                    && lhs.same_value(rhs, 0, meter))
        }
        Expr::Binary(BinOp::Sub, lhs, rhs) => {
            eval_const_number(lhs, env, next, meter).is_some_and(|v| v >= 1.0 - 1e-6)
                && is_provably_unit_interval_memo(rhs, env, unit_memo, next, meter)
        }
        Expr::Call { name, args, .. } => match name.as_str() {
            "smoothstep" | "step" | "saturate" | "abs" | "length" | "distance" | "sqrt" | "exp"
            | "exp2" => true,
            "pow" => args
                .first()
                .is_some_and(|a| is_provably_non_negative_memo(a, env, memo, unit_memo, next, meter)),
            "clamp" => args
                .get(1)
                .and_then(|lo| eval_const_number(lo, env, next, meter))
                .is_some_and(|lo| lo >= 0.0),
            "max" => args
                .iter()
                .any(|a| is_provably_non_negative_memo(a, env, memo, unit_memo, next, meter)),
            "min" | "select" => {
                args.first().is_some_and(|a| {
                    is_provably_non_negative_memo(a, env, memo, unit_memo, next, meter)
                }) && args.get(1).is_some_and(|b| {
                    is_provably_non_negative_memo(b, env, memo, unit_memo, next, meter)
                })
            }
            "mix" => {
                args.first().is_some_and(|a| {
                    is_provably_non_negative_memo(a, env, memo, unit_memo, next, meter)
                }) && args.get(1).is_some_and(|b| {
                    is_provably_non_negative_memo(b, env, memo, unit_memo, next, meter)
                }) && args
                    .get(2)
                    .is_some_and(|t| is_provably_unit_interval_memo(t, env, unit_memo, next, meter))
            }
            _ => false,
        },
        _ => false,
    }
}

/// Returns `true` when `expr` is guaranteed to vanish (all components equal 0)
/// under `zero_env`.
#[allow(clippy::too_many_arguments)]
fn expr_vanishes(
    expr: &Expr,
    zero_env: &ZeroEnv,
    fn_env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    visiting: &mut HashSet<(BindingId, u32)>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if depth >= MAX_DEPTH || meter.out() {
        return false;
    }
    meter.charge(1);
    let next = depth.saturating_add(1);

    if zero_env.contains_expr(expr, meter) {
        return true;
    }

    match expr {
        Expr::Num(v) => *v == 0.0,
        Expr::Local(id, ver) => {
            let key = (*id, *ver);
            if zero_env.zero_locals.contains(&key)
                || zero_env.zero_premultiplied_vec4s.contains(&key)
            {
                return true;
            }
            if let Some(&cached) = memo.get(&key) {
                return cached;
            }
            if !visiting.insert(key) {
                return false;
            }
            let result = local_vanishes(*id, *ver, zero_env, fn_env, memo, visiting, next, meter);
            visiting.remove(&key);
            result
        }
        Expr::Ident(_) => false,
        Expr::Field(base, field) => {
            if let Expr::Local(id, ver) = base.as_ref()
                && zero_env.zero_premultiplied_vec4s.contains(&(*id, *ver))
                && is_color_swizzle(field)
            {
                return true;
            }
            // Inline `textureSample(...).rgb` when `textureSample(...).a` is zero.
            if let Expr::Call { name, .. } = base.as_ref()
                && is_texture_sample_call(name)
                && is_color_swizzle(field)
            {
                let alpha_field = Expr::Field(base.clone(), "a".to_owned());
                if zero_env.contains_expr(&alpha_field, meter) {
                    return true;
                }
            }
            expr_vanishes(base, zero_env, fn_env, memo, visiting, next, meter)
        }
        Expr::Index(base, _) => expr_vanishes(base, zero_env, fn_env, memo, visiting, next, meter),
        Expr::Unary(UnaryOp::Neg | UnaryOp::Pos, inner) => {
            expr_vanishes(inner, zero_env, fn_env, memo, visiting, next, meter)
        }
        Expr::Unary(UnaryOp::Not | UnaryOp::BitNot, _) => false,
        Expr::Binary(BinOp::Mul, lhs, rhs) => {
            if zero_env.contains_expr(lhs, meter) || zero_env.contains_expr(rhs, meter) {
                return true;
            }
            expr_vanishes(lhs, zero_env, fn_env, memo, visiting, next, meter)
                || expr_vanishes(rhs, zero_env, fn_env, memo, visiting, next, meter)
        }
        Expr::Binary(BinOp::Div, lhs, _rhs) => {
            expr_vanishes(lhs, zero_env, fn_env, memo, visiting, next, meter)
        }
        Expr::Binary(BinOp::Add | BinOp::Sub, lhs, rhs) => {
            expr_vanishes(lhs, zero_env, fn_env, memo, visiting, next, meter)
                && expr_vanishes(rhs, zero_env, fn_env, memo, visiting, next, meter)
        }
        Expr::Binary(_, _, _) => false,
        Expr::Call { name, args, .. } => {
            if is_vec_or_scalar_ctor(name) {
                return args.is_empty()
                    || args
                        .iter()
                        .all(|a| expr_vanishes(a, zero_env, fn_env, memo, visiting, next, meter));
            }
            match name.as_str() {
                "mix" if args.len() == 3 => {
                    let Some(x) = args.first() else { return false };
                    let Some(y) = args.get(1) else { return false };
                    let Some(t) = args.get(2) else { return false };
                    let x_zero = expr_vanishes(x, zero_env, fn_env, memo, visiting, next, meter);
                    if !x_zero {
                        return false;
                    }
                    expr_vanishes(y, zero_env, fn_env, memo, visiting, next, meter)
                        || expr_vanishes(t, zero_env, fn_env, memo, visiting, next, meter)
                }
                "clamp" if args.len() == 3 => {
                    let Some(x) = args.first() else { return false };
                    let Some(lo) = args.get(1) else { return false };
                    let Some(hi) = args.get(2) else { return false };
                    if expr_vanishes(hi, zero_env, fn_env, memo, visiting, next, meter) {
                        return true;
                    }
                    expr_vanishes(x, zero_env, fn_env, memo, visiting, next, meter)
                        && expr_vanishes(lo, zero_env, fn_env, memo, visiting, next, meter)
                }
                "min" if args.len() == 2 => args
                    .iter()
                    .any(|a| expr_vanishes(a, zero_env, fn_env, memo, visiting, next, meter)),
                "max" if args.len() == 2 => args
                    .iter()
                    .all(|a| expr_vanishes(a, zero_env, fn_env, memo, visiting, next, meter)),
                "dot" if args.len() == 2 => args
                    .iter()
                    .any(|a| expr_vanishes(a, zero_env, fn_env, memo, visiting, next, meter)),
                "select" if args.len() == 3 => {
                    args.first().is_some_and(|f| {
                        expr_vanishes(f, zero_env, fn_env, memo, visiting, next, meter)
                    }) && args.get(1).is_some_and(|t| {
                        expr_vanishes(t, zero_env, fn_env, memo, visiting, next, meter)
                    })
                }
                "saturate"
                | "abs"
                | "sqrt"
                | "sin"
                | "tan"
                | "sinh"
                | "tanh"
                | "asin"
                | "atan"
                | "floor"
                | "ceil"
                | "round"
                | "trunc"
                | "fract"
                | "length"
                | "pow"
                | "nux_linear_to_srgb"
                | "nux_srgb_to_linear"
                | "nux_linear_channel_to_srgb"
                | "nux_srgb_channel_to_linear" => args
                    .first()
                    .is_some_and(|a| expr_vanishes(a, zero_env, fn_env, memo, visiting, next, meter)),
                "smoothstep" if args.len() == 3 => {
                    args.first()
                        .and_then(|e0| eval_const_number(e0, fn_env, next, meter))
                        .is_some_and(|e0| e0 >= 0.0)
                        && args.get(2).is_some_and(|x| {
                            expr_vanishes(x, zero_env, fn_env, memo, visiting, next, meter)
                        })
                }
                _ => false,
            }
        }
        Expr::Unknown => true,
    }
}

#[allow(clippy::too_many_arguments)]
fn local_vanishes(
    id: BindingId,
    ver: u32,
    zero_env: &ZeroEnv,
    fn_env: &FnEnv<'_, '_>,
    memo: &mut HashMap<(BindingId, u32), bool>,
    visiting: &mut HashSet<(BindingId, u32)>,
    depth: usize,
    meter: &Meter,
) -> bool {
    if let Some(&cached) = memo.get(&(id, ver)) {
        return cached;
    }
    let Some(binding) = fn_env.get(id) else {
        return false;
    };
    let ver_idx = usize::try_from(ver)
        .unwrap_or(binding.updates.len())
        .min(binding.updates.len());

    // Find the highest already-memoized version <= `ver_idx` so every update
    // of a mutable local is evaluated at most once per `ZeroEnv` case (O(N)
    // instead of exponential on long `c = mix(c, ...)` chains).
    let mut start_v = 0usize;
    let mut vanishes = false;
    let mut found_cached = false;
    for v in (0..=ver_idx).rev() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let v_u32 = u32::try_from(v).unwrap_or(u32::MAX);
        if let Some(&cached) = memo.get(&(id, v_u32)) {
            start_v = v;
            vanishes = cached;
            found_cached = true;
            break;
        }
    }

    if !found_cached {
        // In WGSL, only mutable `var` declarations without an initializer are
        // zero-initialized. Immutable bindings with `init: None` are function
        // parameters and must never be assumed to vanish.
        vanishes = zero_env.zero_locals.contains(&(id, 0))
            || zero_env.zero_premultiplied_vec4s.contains(&(id, 0))
            || match &binding.init {
                Some(init) => expr_vanishes(init, zero_env, fn_env, memo, visiting, depth, meter),
                None => binding.mutable,
            };
        if meter.out() {
            return false;
        }
        memo.insert((id, 0), vanishes);
    }

    if !binding.mutable || start_v >= ver_idx {
        return vanishes;
    }

    for (offset, upd) in binding
        .updates
        .get(start_v..ver_idx)
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let next_v = start_v.saturating_add(offset).saturating_add(1);
        let next_v_u32 = u32::try_from(next_v).unwrap_or(u32::MAX);
        if zero_env.zero_locals.contains(&(id, next_v_u32))
            || zero_env.zero_premultiplied_vec4s.contains(&(id, next_v_u32))
        {
            vanishes = true;
            memo.insert((id, next_v_u32), true);
            continue;
        }
        match &upd.kind {
            VarUpdateKind::Assign(rhs) => {
                if upd.in_branch && !vanishes {
                    vanishes = false;
                } else {
                    let rhs_v = expr_vanishes(rhs, zero_env, fn_env, memo, visiting, depth, meter);
                    vanishes = if upd.in_branch { vanishes && rhs_v } else { rhs_v };
                }
            }
            VarUpdateKind::AddAssign(rhs) | VarUpdateKind::SubAssign(rhs) => {
                if vanishes {
                    vanishes = expr_vanishes(rhs, zero_env, fn_env, memo, visiting, depth, meter);
                }
            }
            VarUpdateKind::MulAssign(rhs) => {
                if !upd.in_branch && !vanishes {
                    vanishes = expr_vanishes(rhs, zero_env, fn_env, memo, visiting, depth, meter);
                }
            }
            VarUpdateKind::DivAssign => {}
            VarUpdateKind::FieldAssign { op, rhs, .. } => match op {
                FieldAssignOp::MulAssign | FieldAssignOp::DivAssign => {}
                FieldAssignOp::Assign
                | FieldAssignOp::AddAssign
                | FieldAssignOp::SubAssign => {
                    if vanishes {
                        vanishes =
                            expr_vanishes(rhs, zero_env, fn_env, memo, visiting, depth, meter);
                    }
                }
            },
            VarUpdateKind::Other => {
                vanishes = false;
            }
        }
        if meter.out() {
            return false;
        }
        memo.insert((id, next_v_u32), vanishes);
    }
    vanishes
}

fn is_color_swizzle(field: &str) -> bool {
    !field.is_empty()
        && field.len() <= 4
        && (field.bytes().all(|b| matches!(b, b'r' | b'g' | b'b' | b'a'))
            || field.bytes().all(|b| matches!(b, b'x' | b'y' | b'z' | b'w')))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::{Meter, collect_pass_directive_lines};
    use crate::wgsl::{WgslProblem, analyze};

    fn alpha_problems(wgsl: &str) -> Vec<(String, String)> {
        analyze(wgsl)
            .problems
            .into_iter()
            .filter_map(|p| match p {
                WgslProblem::NonPremultipliedAlpha { fn_name, snippet, .. } => {
                    Some((fn_name, snippet))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn refuses_non_premultiplied_fragment_return() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.2, 0.6, 1.0);
    let a = 1.0 - smoothstep(0.2, 0.5, length(in.uv - vec2<f32>(0.5)));
    return vec4<f32>(rgb, a);
}
"#;
        let found = alpha_problems(src);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
        assert_eq!(found[0].0, "fs_main");
        assert_eq!(found[0].1, "vec4<f32>(rgb, a)");
    }

    #[test]
    fn refuses_non_premultiplied_paint_return() {
        let src = r#"
fn paint(p: NuxPaint) -> vec4<f32> {
    let a = smoothstep(0.0, 1.0, p.uv.x);
    return vec4<f32>(1.0, 0.8, 0.2, a);
}
"#;
        let found = alpha_problems(src);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
        assert_eq!(found[0].0, "paint");
        assert_eq!(found[0].1, "vec4<f32>(1.0, 0.8, 0.2, a)");
    }

    #[test]
    fn refuses_literal_sub_opaque_alpha_with_unscaled_rgb() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let col = vec3<f32>(0.9, 0.4, 0.2);
    return vec4<f32>(col, 0.5);
}
"#;
        let found = alpha_problems(src);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
    }

    #[test]
    fn refuses_forgetting_one_factor_of_alpha_product() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let mask = 1.0 - smoothstep(0.3, 0.5, length(in.uv - vec2<f32>(0.5)));
    let fade = clamp(nux.time, 0.0, 1.0);
    let rgb = vec3<f32>(0.4, 0.8, 1.0);
    return vec4<f32>(rgb * fade, mask * fade);
}
"#;
        let found = alpha_problems(src);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
    }

    #[test]
    fn refuses_local_vec4_binding_returned_directly() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.9, 0.2, 0.3);
    let a = smoothstep(0.1, 0.9, in.uv.y);
    let out = vec4<f32>(rgb, a);
    return out;
}
"#;
        let found = alpha_problems(src);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
    }

    #[test]
    fn allows_premultiplied_rgb_times_alpha_and_vec3_splat() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.2, 0.6, 1.0);
    let a = clamp(1.0 - length(in.uv - vec2<f32>(0.5)), 0.0, 1.0);
    if (in.uv.x > 0.5) {
        return vec4<f32>(vec3<f32>(a) * rgb, a);
    }
    return vec4<f32>(rgb * a, a);
}
"#;
        assert!(alpha_problems(src).is_empty());
    }

    #[test]
    fn allows_let_pm_and_clamped_alpha_binding() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.9, 0.5, 0.2);
    let raw_a = 1.0 - smoothstep(0.2, 0.5, length(in.uv - vec2<f32>(0.5)));
    let pm = rgb * raw_a;
    let a = clamp(raw_a, 0.0, 1.0);
    return vec4<f32>(pm, a);
}
"#;
        assert!(alpha_problems(src).is_empty());
    }

    #[test]
    fn allows_opaque_alpha_and_transparent_zero_returns() {
        let src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    if (in.uv.x < 0.1) {
        return vec4<f32>(0.0);
    }
    if (in.uv.x < 0.2) {
        return vec4<f32>(0.0, 0.0, 0.0, in.uv.y);
    }
    return vec4<f32>(in.uv.x, in.uv.y, 0.5, 1.0);
}
"#;
        assert!(alpha_problems(src).is_empty());
    }

    #[test]
    fn ignores_non_color_helper_functions_returning_vec4() {
        let src = r#"
fn pack(v: vec3<f32>, w: f32) -> vec4<f32> {
    return vec4<f32>(v, w);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let p = pack(vec3<f32>(in.uv, 0.5), 0.25);
    return vec4<f32>(p.rgb * p.a, p.a);
}
"#;
        assert!(alpha_problems(src).is_empty());
    }

    #[test]
    fn allows_premultiplied_layer_samples_porter_duff_and_clamps() {
        let layer_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    let graded = mix(base.rgb, vec3<f32>(1.0, 0.7, 0.9) * base.a, 0.5);
    return vec4<f32>(graded, base.a);
}
"#;
        assert!(alpha_problems(layer_src).is_empty());

        let clamp_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let col = vec3f(0.8, 0.6, 0.4);
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4f(min(col, vec3f(a)), a);
}
"#;
        assert!(alpha_problems(clamp_src).is_empty());

        let porter_duff_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let ring = smoothstep(0.2, 0.4, in.uv.x);
    let slider = smoothstep(0.5, 0.7, in.uv.y);
    let fill = vec3f(0.9, 0.4, 0.2);
    let tone = vec3f(0.2, 0.5, 0.9);
    return vec4f(tone * ring * (1.0 - slider) + slider * fill, ring + slider * (1.0 - ring));
}
"#;
        assert!(alpha_problems(porter_duff_src).is_empty());

        let loop_accum_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    var rgb = vec3<f32>(0.0);
    var a = 0.0;
    for (var i = 0; i < 4; i++) {
        let cover = smoothstep(0.1, 0.5, in.uv.x);
        rgb = mix(rgb, vec3<f32>(0.8, 0.3, 0.2), cover);
        a = mix(a, 1.0, cover);
    }
    return vec4<f32>(rgb, a);
}
"#;
        assert!(alpha_problems(loop_accum_src).is_empty());

        let white_alpha_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(vec3<f32>(a), a);
}
"#;
        assert!(alpha_problems(white_alpha_src).is_empty());
    }

    #[test]
    fn skips_intermediate_multipass_buffers_and_checks_final_pass() {
        let valid_mp = r#"
/// @pass sim reads=sim.prev
@fragment
fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    let vel = vec3<f32>(in.uv, 0.5);
    let pressure = in.uv.x * 0.5;
    return vec4<f32>(vel, pressure);
}

/// @pass display reads=sim
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let sim_val = textureSample(sim, sim_sampler, in.uv);
    return vec4<f32>(sim_val.rgb, 1.0);
}
"#;
        assert!(alpha_problems(valid_mp).is_empty());

        let bad_final_mp = r#"
/// @pass sim
@fragment
fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 0.25);
}

/// @pass display reads=sim
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let col = vec3<f32>(0.9, 0.4, 0.2);
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(col, a);
}
"#;
        let found = alpha_problems(bad_final_mp);
        assert_eq!(found.len(), 1, "expected final pass finding: {found:?}");
        assert_eq!(found[0].0, "fs_main");

        // Five-pass depth-of-field pipeline (Velvia viewfinder pattern):
        // intermediate offscreen passes pack CoC data into `.a`, while the final
        // composited pass returns opaque `1.0` alpha -> 0 findings.
        let five_pass_coc = r#"
/// @pass ease scale=0.05 reads=ease.prev
@fragment
fn fs_ease(in: NuxVert) -> @location(0) vec4<f32> {
    let was = textureSampleLevel(ease_prev, ease_prev_sampler, vec2<f32>(0.5), 0.0);
    return vec4<f32>(mix(was.rgb, vec3<f32>(0.5), 0.1), 1.0);
}

/// @pass plate scale=0.5
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
    let c = vec3<f32>(in.uv, 0.25);
    let calm = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(c, calm * 0.5 + 0.5);
}

/// @pass bokeh scale=0.5 reads=plate,ease
@fragment
fn fs_bokeh(in: NuxVert) -> @location(0) vec4<f32> {
    let here = textureSampleLevel(plate, plate_sampler, in.uv, 0.0);
    let spread = abs(here.a * 2.0 - 1.0);
    return vec4<f32>(here.rgb, clamp(spread * 0.8, 0.0, 1.0));
}

/// @pass settle scale=0.5 reads=bokeh,ease
@fragment
fn fs_settle(in: NuxVert) -> @location(0) vec4<f32> {
    let mid = textureSampleLevel(bokeh, bokeh_sampler, in.uv, 0.0);
    return vec4<f32>(mid.rgb, mid.a);
}

/// @pass develop reads=settle,ease
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
    let soft = textureSampleLevel(settle, settle_sampler, in.uv, 0.0);
    return vec4<f32>(clamp(soft.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;
        assert!(
            alpha_problems(five_pass_coc).is_empty(),
            "intermediate CoC-packing passes must not trigger non-premultiplied alpha: {:?}",
            alpha_problems(five_pass_coc)
        );

        // A mid-line block comment containing a commented-out `/// @pass` after
        // the real final pass must NOT hide a non-premultiplied final pass.
        let commented_trailing_pass = r#"
/// @pass plate scale=0.5
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, in.uv.x);
}

/// @pass develop reads=plate
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.9, 0.4, 0.2);
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(rgb, a);
}

const UNUSED: f32 = 1.0; /*
/// @pass disabled_pass reads=develop
@fragment
fn fs_disabled(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
*/
"#;
        let found_commented = alpha_problems(commented_trailing_pass);
        assert_eq!(
            found_commented.len(),
            1,
            "mid-line block-commented @pass must not bypass real final pass: {found_commented:?}"
        );
        assert_eq!(found_commented[0].0, "fs_develop");
    }

    #[test]
    fn pass_directive_scanner_handles_nested_comments_inline_comments_struct_inputs_and_eof() {
        let meter = Meter::new(100_000);

        // 1. Nested `/* /* */ */` block comments must ignore commented-out `@pass` directives
        //    and keep scanning real directives after the outer `*/` closes.
        let nested_comments = r#"
/* outer /* inner
/// @pass fake_inside_nested
*/
/// @pass still_inside_outer
*/
/// @pass plate
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, in.uv.x);
}

/// @pass develop reads=plate
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.9, 0.4, 0.2);
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(rgb, a);
}
"#;
        assert_eq!(collect_pass_directive_lines(nested_comments, &meter).len(), 2);
        let found_nested = alpha_problems(nested_comments);
        assert_eq!(found_nested.len(), 1, "{found_nested:?}");
        assert_eq!(found_nested[0].0, "fs_develop");

        // 2. `// /*` line comment must NOT open a block comment; the next line's `/// @pass`
        //    and an inline `/* */ /// @pass` on the same line must both be recognized.
        let line_comment_and_inline = r#"
// /* not a block comment opener
/// @pass plate
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, in.uv.x);
}

/* leading block comment */ /// @pass develop reads=plate
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.5, 1.0);
}
"#;
        assert_eq!(collect_pass_directive_lines(line_comment_and_inline, &meter).len(), 2);
        assert!(
            alpha_problems(line_comment_and_inline).is_empty(),
            "both passes must be recognized so fs_plate is skipped: {:?}",
            alpha_problems(line_comment_and_inline)
        );

        // 3. `struct/*c*/Inputs {` (and preceded on the same line by another decl) must still
        //    enter `struct Inputs` mode so doc comments inside `struct Inputs` are never treated
        //    as `@pass` directives, and bare `/// @pass   ` with no name is ignored.
        let struct_comment_inputs = r#"
const X: f32 = 1.0; struct/*c*/Inputs {
    /// @pass not_a_real_pass
    /// default=0.5 range=0..1
    amount: f32,
}

/// @pass   
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(vec3<f32>(1.0, 0.5, 0.2), a);
}
"#;
        assert!(
            collect_pass_directive_lines(struct_comment_inputs, &meter).is_empty(),
            "struct/*c*/Inputs doc and nameless @pass must not count as pass directives"
        );
        let found_struct = alpha_problems(struct_comment_inputs);
        assert_eq!(found_struct.len(), 1, "{found_struct:?}");
        assert_eq!(found_struct[0].0, "fs_main");

        // 4. Unterminated `/*` block comment at EOF must never panic or treat trailing
        //    commented `@pass` text as an active pass directive.
        let unterminated = r#"
/// @pass plate
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, in.uv.x);
}

/// @pass develop reads=plate
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(vec3<f32>(0.8, 0.3, 0.1), a);
}

/* unterminated block comment
/// @pass trailing_commented_pass reads=develop
"#;
        assert_eq!(collect_pass_directive_lines(unterminated, &meter).len(), 2);
        let found_unterminated = alpha_problems(unterminated);
        assert_eq!(found_unterminated.len(), 1, "{found_unterminated:?}");
        assert_eq!(found_unterminated[0].0, "fs_develop");
    }

    #[test]
    fn allows_nonzero_init_monotonic_alpha_accumulator_and_premultiplied_helpers() {
        // Pattern 1: Non-zero-initialized monotonic Porter-Duff alpha accumulator (e.g. kanso/dial.wgsl).
        let dial_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let shadow = 0.31 * (1.0 - smoothstep(0.75, 1.26, length(in.uv - 0.5)));
    let halo = 0.32 * (1.0 - smoothstep(0.76, 1.28, length(in.uv - 0.5)));
    var col = vec3f(0.227, 0.128, 0.047) * shadow + vec3f(1.0, 0.727, 0.26) * halo * (1.0 - shadow);
    var alpha = shadow + halo * (1.0 - shadow);
    let coverage = 1.0 - smoothstep(0.4, 0.5, length(in.uv - 0.5));
    col = mix(col, vec3f(0.8, 0.6, 0.3), coverage);
    alpha = mix(alpha, 1.0, coverage);
    let mask = 1.0 - smoothstep(0.2, 0.3, length(in.uv - 0.5));
    col = mix(col, vec3f(0.95, 0.9, 0.8), mask);
    alpha = mix(alpha, 1.0, mask);
    return vec4f(col + vec3f(0.032) * alpha, alpha);
}
"#;
        assert!(alpha_problems(dial_src).is_empty());

        // Pattern 2: Premultiplied-preserving helper returning `mix(under, vec4(c, 1.0), a)` (e.g. thunder.wgsl).
        let thunder_src = r#"
fn puff(uv: vec2<f32>, under: vec4<f32>) -> vec4<f32> {
    let a = 1.0 - smoothstep(0.4, 0.5, length(uv - vec2<f32>(0.5)));
    let c = vec3<f32>(0.9, 0.92, 0.96);
    return mix(under, vec4<f32>(c, 1.0), a);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    var c = puff(in.uv, vec4<f32>(0.0));
    c = puff(in.uv + vec2<f32>(0.1, 0.0), c);
    let belly = 1.0 - smoothstep(0.2, 0.3, length(in.uv - vec2<f32>(0.5)));
    let col = mix(c, vec4<f32>(1.0, 0.95, 0.7, 1.0), belly);
    let shine = 0.5;
    return vec4<f32>(mix(col.rgb, vec3<f32>(1.0), shine * col.a), col.a);
}
"#;
        assert!(alpha_problems(thunder_src).is_empty());

        // Pattern 3: Transitive helper chain `glaze` -> `sculpt` -> `closeup` (e.g. grip.wgsl).
        let grip_src = r#"
fn glaze(c: vec4f, color: vec3f, amount: f32) -> vec4f {
    let a = clamp(amount, 0.0, 1.0);
    return vec4f(c.rgb * (1.0 - a) + color * a, c.a * (1.0 - a) + a);
}

fn sculpt(c0: vec4f, d: f32, tint: vec3f) -> vec4f {
    var c = c0;
    if (d < 58.0) {
        c = glaze(c, tint, 1.0 - smoothstep(-1.6, 1.6, d));
    }
    return c;
}

fn closeup(p: vec2f) -> vec4f {
    if (p.y > 55.0) {
        return vec4f(0.0);
    }
    var c = sculpt(vec4f(0.0), length(p), vec3f(0.82, 0.53, 0.46));
    return glaze(c, vec3f(0.9, 0.7, 0.6), 0.5);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var c = vec4f(0.0);
    if (in.uv.x < 0.5) {
        c = closeup(in.uv * 100.0);
    }
    return vec4f(c.rgb + c.a * 0.04, c.a);
}
"#;
        assert!(alpha_problems(grip_src).is_empty());
    }

    #[test]
    fn refuses_unpremultiplied_helper_return_repacked_without_scaling() {
        let bad_helper_use = r#"
fn pack(v: vec3<f32>, w: f32) -> vec4<f32> {
    return vec4<f32>(v, w);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let p = pack(vec3<f32>(0.9, 0.4, 0.2), smoothstep(0.0, 1.0, in.uv.x));
    return vec4<f32>(p.rgb, p.a);
}
"#;
        let found = alpha_problems(bad_helper_use);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
        assert_eq!(found[0].1, "vec4<f32>(p.rgb, p.a)");

        // Mutating `.r` on a premultiplied vec4 inside a helper breaks premultiplication.
        let bad_field_mutate_helper = r#"
fn corrupt(c0: vec4f) -> vec4f {
    var c = c0;
    c.r = 1.0;
    return c;
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    let c = corrupt(base);
    return vec4f(c.rgb, c.a);
}
"#;
        let found = alpha_problems(bad_field_mutate_helper);
        assert_eq!(found.len(), 1, "expected 1 finding: {found:?}");
    }

    #[test]
    fn enforces_soundness_across_direct_helpers_field_updates_ssa_clamps_and_module_consts() {
        // Direct straight-alpha helper return (and local alias) refused at call site,
        // while valid opaque/premultiplied calls to the same helper pass.
        let direct_bad_helper = r#"
fn pack(v: vec3f, w: f32) -> vec4f {
    return vec4f(v, w);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    if (in.uv.x < 0.2) {
        return pack(vec3f(1.0), 0.0);
    }
    let c = pack(vec3f(0.8, 0.2, 0.1), smoothstep(0.0, 1.0, in.uv.y));
    return c;
}
"#;
        let found = alpha_problems(direct_bad_helper);
        assert_eq!(found.len(), 2, "expected 2 call-site findings: {found:?}");
        assert!(found[0].1.starts_with("pack("));
        assert!(found[1].1.starts_with("pack("));

        let direct_good_helper = r#"
fn pack(v: vec3f, w: f32) -> vec4f {
    return vec4f(v, w);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let a = smoothstep(0.0, 1.0, in.uv.x);
    if (in.uv.y < 0.5) {
        return pack(vec3f(0.2, 0.6, 1.0), 1.0);
    }
    return pack(vec3f(0.2, 0.6, 1.0) * a, a);
}
"#;
        assert!(alpha_problems(direct_good_helper).is_empty());

        // Helper parameter is NOT zero-initialized: `fade(c, a) -> vec4f(c.rgb, a)` must not certify.
        let bad_param_helper = r#"
fn fade(c: vec4f, a: f32) -> vec4f {
    return vec4f(c.rgb, a);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let f = fade(vec4f(1.0), 0.0);
    return vec4f(f.rgb, f.a);
}
"#;
        assert_eq!(alpha_problems(bad_param_helper).len(), 1);

        // Mutable component mutation & conditional bad whole-color assignment refused,
        // while `c.rgb *= c.a` passes.
        let bad_field_update = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var c = vec4f(0.0);
    c.r = 1.0;
    return c;
}
"#;
        assert_eq!(alpha_problems(bad_field_update).len(), 1);

        let bad_conditional_assign = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var c = vec4f(0.0);
    let a = smoothstep(0.0, 1.0, in.uv.x);
    if (in.uv.y > 0.5) {
        c = vec4f(vec3f(0.9, 0.2, 0.1), a);
    }
    return c;
}
"#;
        assert_eq!(alpha_problems(bad_conditional_assign).len(), 1);

        let good_post_premul = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let a = smoothstep(0.0, 1.0, in.uv.x);
    var c = vec4f(vec3f(0.9, 0.2, 0.1), a);
    c.rgb *= c.a;
    return c;
}
"#;
        assert!(alpha_problems(good_post_premul).is_empty());

        // Negative-capable clamp/saturate input must not propagate `x == 0`.
        let bad_saturated_clamp = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let x = in.uv.x - 0.5;
    return vec4f(vec3f(abs(x)), clamp(x, 0.0, 1.0));
}
"#;
        assert_eq!(alpha_problems(bad_saturated_clamp).len(), 1);

        // SSA versioning: later reassignment of mutable alpha cannot retroactively prove earlier RGB vanishes.
        let bad_reassigned_alpha = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var a = 1.0;
    let rgb = vec3f(a);
    a = 0.0;
    return vec4f(rgb, a);
}
"#;
        assert_eq!(alpha_problems(bad_reassigned_alpha).len(), 1);

        // Module-level opaque constant recognized.
        let good_module_const = r#"
const OPAQUE: f32 = 1.0;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    return vec4f(vec3f(1.0, 0.5, 0.2), OPAQUE);
}
"#;
        assert!(alpha_problems(good_module_const).is_empty());

        // Mutable RGB scaled by constant alpha accepted.
        let good_const_alpha_mul_assign = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let a = 0.5;
    var rgb = vec3f(1.0, 0.4, 0.2);
    rgb *= a;
    return vec4f(rgb, a);
}
"#;
        assert!(alpha_problems(good_const_alpha_mul_assign).is_empty());

        // Adversarial DAG blowup chains stay strictly bounded and linear in source size.
        let mut dag_mul = String::from("@fragment fn fs_main(in: NuxVert) -> @location(0) vec4f {\nlet a0 = in.uv.x;\n");
        for k in 1..=25 {
            dag_mul.push_str(&format!("let a{k} = a{prev} * a{prev};\n", prev = k - 1));
        }
        dag_mul.push_str("return vec4f(vec3f(1.0), a25);\n}\n");
        assert_eq!(alpha_problems(&dag_mul).len(), 1);

        let mut dag_max = String::from("@fragment fn fs_main(in: NuxVert) -> @location(0) vec4f {\nlet a0 = in.uv.x;\n");
        for k in 1..=35 {
            dag_max.push_str(&format!("let a{k} = max(a{prev}, a{prev});\n", prev = k - 1));
        }
        dag_max.push_str("return vec4f(vec3f(1.0), a35);\n}\n");
        assert_eq!(alpha_problems(&dag_max).len(), 1);

        // Long sequential self-updating mix chain (e.g. boo/shaders/world.wgsl) stays strictly linear.
        let mut long_mix = String::from("@fragment fn fs_main(in: NuxVert) -> @location(0) vec4f {\nvar c = vec3f(0.45, 0.71, 0.65);\n");
        for k in 0..45 {
            long_mix.push_str(&format!("c = mix(c, vec3f(0.1, 0.2, 0.3), smoothstep(0.0, 1.0, in.uv.x + {k}.0));\n"));
        }
        long_mix.push_str("let aa = 1.0 - smoothstep(0.9, 1.0, length(in.uv));\nreturn vec4f(c * aa, aa);\n}\n");
        assert!(alpha_problems(&long_mix).is_empty());

        // Field mutation after an uncertified helper initializer that passed at call site.
        let bad_field_after_helper = r#"
fn pack(v: vec3f, a: f32) -> vec4f {
    return vec4f(v, a);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var c = pack(vec3f(0.0), 0.0);
    c.r = 1.0;
    return c;
}
"#;
        assert_eq!(alpha_problems(bad_field_after_helper).len(), 1);

        // Opaque alpha preserved across RGB component writes.
        let good_opaque_field_write = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var c = vec4f(0.0, 0.0, 0.0, 1.0);
    c.r = 1.0;
    c.g = 0.5;
    return c;
}
"#;
        assert!(alpha_problems(good_opaque_field_write).is_empty());

        // Extrapolating `mix` outside `[0, 1]` must not certify nonnegative input to `saturate`.
        let bad_extrapolated_mix = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let x = mix(0.0, 1.0, in.uv.x - 0.5);
    return vec4f(vec3f(abs(x)), saturate(x));
}
"#;
        assert_eq!(alpha_problems(bad_extrapolated_mix).len(), 1);

        // Helper scalar parameters must shadow identically named module constants.
        let bad_shadowed_const = r#"
const a: f32 = 1.0;

fn pack(v: vec3f, a: f32) -> vec4f {
    return vec4f(v, a);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    return pack(vec3f(1.0), 0.0);
}
"#;
        assert_eq!(alpha_problems(bad_shadowed_const).len(), 1);

        // Single-arg vector copy `vec4f(v)` must not treat `v` as a scalar alpha splat.
        let bad_vec4_copy = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let v = vec4f(1.0, 0.0, 0.0, 0.0);
    let c = vec4f(v);
    return vec4f(v.rgb, c.a);
}
"#;
        assert_eq!(alpha_problems(bad_vec4_copy).len(), 1);

        // Repacking a valid constant-alpha premultiplied vec4 preserves the proof.
        let good_const_repack = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let c = vec4f(0.25, 0.0, 0.0, 0.5);
    return vec4f(c.rgb, c.a);
}
"#;
        assert!(alpha_problems(good_const_repack).is_empty());

        // Preserving field mutations (`*=` and `c.r = c.g`) after a call-site-passed helper stay valid.
        let good_field_after_helper = r#"
fn pack(v: vec3f, a: f32) -> vec4f {
    return vec4f(v, a);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    var c = pack(vec3f(0.0), 0.0);
    c.r *= 0.5;
    c.r = c.g;
    return c;
}
"#;
        assert!(alpha_problems(good_field_after_helper).is_empty());

        // Scalar alpha extraction resolves vector-valued local RGB arguments.
        let good_vec3_local_alpha = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4f {
    let rgb = vec3f(1.0);
    let a = in.uv.x;
    let c = vec4f(rgb, a);
    return vec4f(rgb * a, c.a);
}
"#;
        assert!(alpha_problems(good_vec3_local_alpha).is_empty());
    }
}
