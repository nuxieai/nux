//! Pure-Rust, zero-dependency, metered WGSL hook reader for Primer
//! (`shader`, `shader-effect`, `shader-paint` in `nux/graphics`).
//!
//! Peer to [`crate::luau`]: reads a `.wgsl` hook file's optional
//! `struct Inputs { ... }` (field names, supported uniform types, and `///`
//! `color` / `default=...` / `range=min..max` directives), Group 1
//! `texture_2d<f32>` bindings, and hook entry points (`fs_main`, `vs_main`,
//! `paint`) with exact source [`Span`]s. All loops charge [`Meter`] and exit
//! immediately on `meter.out()`.

use std::collections::HashMap;

use crate::check::meter::Meter;
use crate::syntax::{Pos, Span};

/// Supported Primer hook uniform kinds reflected from `struct Inputs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WgslInputKind {
    F32,
    Vec2,
    Vec3,
    Vec4,
    Color,
    Bool,
    U32,
    I32,
}

impl WgslInputKind {
    pub fn component_count(self) -> usize {
        match self {
            Self::F32 | Self::Bool | Self::U32 | Self::I32 => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 | Self::Color => 4,
        }
    }
}

/// One declared uniform field in `struct Inputs`.
#[derive(Debug, Clone, PartialEq)]
pub struct WgslInput {
    pub name: String,
    pub kind: WgslInputKind,
    pub default: Option<[f32; 4]>,
    pub range: Option<(f32, f32)>,
    pub span: Span,
}

/// One declared Group 1 sampled texture binding (`@group(1) @binding(1..=7)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WgslTexture {
    pub name: String,
    pub binding: u8,
    pub span: Span,
}

/// A problem found while reading a `.wgsl` hook file, with its source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WgslProblem {
    UnsupportedFieldType { span: Span, name: String, found: String },
    DuplicateInput { span: Span, name: String, first: Span },
    ReservedFieldName { span: Span, name: String },
    BadAnnotation { span: Span, detail: String },
    ColorOnNonVec4 { span: Span, name: String, found: String },
    DefaultOutOfRange { span: Span, name: String, detail: String },
    ReservedStructRedeclared { span: Span, name: String },
    NonPremultipliedAlpha { span: Span, fn_name: String, snippet: String },
}

/// Result of statically reading one `.wgsl` hook file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WgslAnalysis {
    pub inputs: Vec<WgslInput>,
    input_index: HashMap<String, usize>,
    pub textures: Vec<WgslTexture>,
    pub has_vertex_entry: bool,
    pub has_fragment_entry: bool,
    pub has_paint_fn: bool,
    pub has_material3d_fn: bool,
    pub has_material3d_vertex_fn: bool,
    pub is_material3d_hook: bool,
    pub material3d_unlit: bool,
    pub references_layer: bool,
    pub references_prev: bool,
    pub references_stroke_uv: bool,
    pub references_time: bool,
    pub problems: Vec<WgslProblem>,
}

impl WgslAnalysis {
    /// Looks up a declared `Inputs` field by name in O(1).
    pub fn input_by_name(&self, name: &str) -> Option<&WgslInput> {
        let &idx = self.input_index.get(name)?;
        self.inputs.get(idx)
    }
}

#[derive(Debug, Default)]
struct PendingAnnotation {
    is_color: bool,
    is_bool: bool,
    default: Option<[f32; 4]>,
    range: Option<(f32, f32)>,
    has_any: bool,
}

fn line_span(line_no: usize, start_col: usize, end_col: usize) -> Span {
    let ln = u32::try_from(line_no).unwrap_or(u32::MAX);
    let sc = u32::try_from(start_col).unwrap_or(u32::MAX);
    let ec = u32::try_from(end_col).unwrap_or(u32::MAX);
    Span::new(Pos::new(ln, sc), Pos::new(ln, ec))
}

fn parse_hex_color(hex: &str) -> Option<[f32; 4]> {
    let hex = hex.strip_prefix('#')?;
    let pair = |start: usize| -> Option<f32> {
        let end = start.checked_add(2)?;
        let s = hex.get(start..end)?;
        u8::from_str_radix(s, 16).ok().map(|v| f32::from(v) / 255.0)
    };
    let nibble = |start: usize| -> Option<f32> {
        let end = start.checked_add(1)?;
        let s = hex.get(start..end)?;
        u8::from_str_radix(s, 16)
            .ok()
            .map(|v| f32::from(v.saturating_mul(17)) / 255.0)
    };
    match hex.len() {
        3 => Some([nibble(0)?, nibble(1)?, nibble(2)?, 1.0]),
        4 => Some([nibble(0)?, nibble(1)?, nibble(2)?, nibble(3)?]),
        6 => Some([pair(0)?, pair(2)?, pair(4)?, 1.0]),
        8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
        _ => None,
    }
}

fn parse_default(raw: &str, meter: &Meter) -> Result<([f32; 4], bool, bool), String> {
    if raw.starts_with('#') {
        let rgba = parse_hex_color(raw)
            .ok_or_else(|| format!("invalid hex color default `{raw}`"))?;
        return Ok((rgba, true, false));
    }
    if raw == "true" {
        return Ok(([1.0, 0.0, 0.0, 0.0], false, true));
    }
    if raw == "false" {
        return Ok(([0.0, 0.0, 0.0, 0.0], false, true));
    }
    let mut values = [0.0f32; 4];
    let mut count = 0usize;
    for part in raw.split(',') {
        meter.charge(1);
        if meter.out() {
            return Ok((values, false, false));
        }
        let Some(slot) = values.get_mut(count) else {
            return Err(format!("default `{raw}` has more than 4 components"));
        };
        let v: f32 = part
            .trim()
            .parse()
            .map_err(|_| format!("invalid numeric default `{raw}`"))?;
        if !v.is_finite() {
            return Err(format!("default `{raw}` must be finite"));
        }
        *slot = v;
        count = count.saturating_add(1);
    }
    if count == 0 {
        return Err(format!("empty default `{raw}`"));
    }
    Ok((values, false, false))
}

fn parse_range(raw: &str) -> Result<(f32, f32), String> {
    let (lo_s, hi_s) = raw
        .split_once("..")
        .ok_or_else(|| format!("range `{raw}` must use `min..max`"))?;
    let lo: f32 = lo_s
        .trim()
        .parse()
        .map_err(|_| format!("invalid range lower bound `{lo_s}`"))?;
    let hi: f32 = hi_s
        .trim()
        .parse()
        .map_err(|_| format!("invalid range upper bound `{hi_s}`"))?;
    if !lo.is_finite() || !hi.is_finite() || lo > hi {
        return Err(format!("range `{raw}` must have finite bounds with min <= max"));
    }
    Ok((lo, hi))
}

fn contains_ident(line: &str, ident: &str, meter: &Meter) -> bool {
    let bytes = line.as_bytes();
    let needle = ident.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let limit = bytes.len().saturating_sub(needle.len());
    let mut i = 0usize;
    while i <= limit {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        let end = i.saturating_add(needle.len());
        if bytes.get(i..end) == Some(needle) {
            let left_ok = i == 0
                || bytes
                    .get(i.saturating_sub(1))
                    .is_none_or(|&b| !is_id(b));
            let right_ok = bytes.get(end).is_none_or(|&b| !is_id(b));
            if left_ok && right_ok {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// Returns `true` when `code` (comment-stripped WGSL) contains a function
/// declaration `fn <fn_name>(` across arbitrary whitespace and line breaks.
fn has_fn_decl(code: &str, fn_name: &str, meter: &Meter) -> bool {
    let bytes = code.as_bytes();
    let needle = fn_name.as_bytes();
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0usize;
    while i.saturating_add(2) <= bytes.len() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if bytes.get(i..i.saturating_add(2)) == Some(b"fn") {
            let left_ok = i == 0 || bytes.get(i.saturating_sub(1)).is_none_or(|&b| !is_id(b));
            let after_fn = i.saturating_add(2);
            let right_ok = bytes.get(after_fn).is_some_and(u8::is_ascii_whitespace);
            if left_ok && right_ok {
                let mut j = after_fn;
                while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
                    meter.charge(1);
                    if meter.out() {
                        return false;
                    }
                    j = j.saturating_add(1);
                }
                let name_end = j.saturating_add(needle.len());
                if bytes.get(j..name_end) == Some(needle)
                    && bytes.get(name_end).is_none_or(|&b| !is_id(b))
                {
                    let mut k = name_end;
                    while bytes.get(k).is_some_and(u8::is_ascii_whitespace) {
                        meter.charge(1);
                        if meter.out() {
                            return false;
                        }
                        k = k.saturating_add(1);
                    }
                    if bytes.get(k) == Some(&b'(') {
                        return true;
                    }
                }
            }
        }
        i = i.saturating_add(1);
    }
    false
}

fn parse_wgsl_field_type(raw: &str, is_color: bool, is_bool: bool) -> Result<WgslInputKind, String> {
    let compact: String = raw
        .trim()
        .trim_end_matches(',')
        .trim_end_matches(';')
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    match compact.as_str() {
        "f32" => Ok(WgslInputKind::F32),
        "u32" => Ok(if is_bool {
            WgslInputKind::Bool
        } else {
            WgslInputKind::U32
        }),
        "i32" => Ok(WgslInputKind::I32),
        "vec2<f32>" | "vec2f" => Ok(WgslInputKind::Vec2),
        "vec3<f32>" | "vec3f" => Ok(WgslInputKind::Vec3),
        "vec4<f32>" | "vec4f" => Ok(if is_color {
            WgslInputKind::Color
        } else {
            WgslInputKind::Vec4
        }),
        _ => Err(compact),
    }
}

fn strip_line_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or("")
}

/// Strips `//` line comments and nested `/* ... */` block comments from WGSL source.
fn strip_wgsl_comments(source: &str, meter: &Meter) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0usize;
    let mut block_depth = 0usize;
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return String::new();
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
                out.push(' ');
            } else {
                if b == b'\n' {
                    out.push('\n');
                }
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && next == b'/' {
            while i < bytes.len() && bytes.get(i).copied() != Some(b'\n') {
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && next == b'*' {
            block_depth = 1;
            i = i.saturating_add(2);
            out.push(' ');
            continue;
        }
        // Preserve full UTF-8 scalar values cleanly.
        if let Some(ch) = source.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i = i.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WgslTok<'a> {
    Ident(&'a str),
    Punct(char),
    Other,
}

fn tokenize_wgsl<'a>(source: &'a str, meter: &Meter) -> Vec<WgslTok<'a>> {
    let bytes = source.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        meter.charge(1);
        if meter.out() {
            return Vec::new();
        }
        let b = bytes.get(i).copied().unwrap_or(0);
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
                toks.push(WgslTok::Ident(ident));
            }
            continue;
        }
        // Consume numeric literals (including decimal point and exponent/suffix)
        // as a single `Other` token so a decimal point like `14.0 - f.time`
        // never produces a stray `Punct('.')` before the next identifier.
        if b.is_ascii_digit() {
            i = i.saturating_add(1);
            while i < bytes.len() {
                let c = bytes.get(i).copied().unwrap_or(0);
                if c.is_ascii_alphanumeric() || c == b'.' || c == b'_' {
                    i = i.saturating_add(1);
                } else {
                    break;
                }
            }
            toks.push(WgslTok::Other);
            continue;
        }
        if matches!(b, b'(' | b')' | b'{' | b'}' | b':' | b'.' | b',' | b'=' | b';') {
            toks.push(WgslTok::Punct(b as char));
        } else {
            toks.push(WgslTok::Other);
        }
        i = i.saturating_add(1);
    }
    toks
}

/// Returns `true` when any function taking a parameter whose type is in
/// `param_types` accesses `.<field>` on that parameter or a simple local alias.
/// Ignores comments and unrelated locals.
fn detect_param_field_access_toks(
    toks: &[WgslTok<'_>],
    param_types: &[&str],
    field: &str,
    meter: &Meter,
) -> bool {
    let mut i = 0usize;
    while i < toks.len() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if toks.get(i) != Some(&WgslTok::Ident("fn")) {
            i = i.saturating_add(1);
            continue;
        }
        // Advance to `(` of parameter list.
        let mut j = i.saturating_add(1);
        while j < toks.len() && toks.get(j) != Some(&WgslTok::Punct('(')) {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            j = j.saturating_add(1);
        }
        if j >= toks.len() {
            break;
        }
        // Scan parameter list for `<ident> : <ParamType>` (tracking nested parens).
        let mut matched_vars: Vec<&str> = Vec::new();
        let mut depth = 1usize;
        j = j.saturating_add(1);
        while j < toks.len() && depth > 0 {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            match toks.get(j) {
                Some(WgslTok::Punct('(')) => depth = depth.saturating_add(1),
                Some(WgslTok::Punct(')')) => depth = depth.saturating_sub(1),
                Some(WgslTok::Ident(name))
                    if depth == 1
                        && toks.get(j.saturating_add(1)) == Some(&WgslTok::Punct(':'))
                        && matches!(
                            toks.get(j.saturating_add(2)),
                            Some(WgslTok::Ident(ty)) if param_types.contains(ty)
                        ) =>
                {
                    matched_vars.push(name);
                }
                _ => {}
            }
            j = j.saturating_add(1);
        }
        // Advance to opening `{` of the function body.
        while j < toks.len() && toks.get(j) != Some(&WgslTok::Punct('{')) {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            j = j.saturating_add(1);
        }
        if j >= toks.len() {
            break;
        }
        let body_start = j.saturating_add(1);
        let mut brace_depth = 1usize;
        let mut k = body_start;
        while k < toks.len() && brace_depth > 0 {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            match toks.get(k) {
                Some(WgslTok::Punct('{')) => brace_depth = brace_depth.saturating_add(1),
                Some(WgslTok::Punct('}')) => brace_depth = brace_depth.saturating_sub(1),
                Some(WgslTok::Ident(kw))
                    if matches!(*kw, "let" | "var" | "const")
                        && !matched_vars.is_empty() =>
                {
                    // Track simple `let alias = p;` or `let alias: Type = p;` aliases.
                    if let Some(WgslTok::Ident(alias)) = toks.get(k.saturating_add(1)) {
                        let mut m = k.saturating_add(2);
                        while m < toks.len()
                            && !matches!(toks.get(m), Some(WgslTok::Punct('=') | WgslTok::Punct(';')))
                        {
                            meter.charge(1);
                            if meter.out() {
                                return false;
                            }
                            m = m.saturating_add(1);
                        }
                        if toks.get(m) == Some(&WgslTok::Punct('='))
                            && let Some(WgslTok::Ident(rhs)) = toks.get(m.saturating_add(1))
                            && toks.get(m.saturating_add(2)) == Some(&WgslTok::Punct(';'))
                            && matched_vars.contains(rhs)
                            && !matched_vars.contains(alias)
                        {
                            matched_vars.push(alias);
                        }
                    }
                }
                Some(WgslTok::Ident(var))
                    if !matched_vars.is_empty()
                        && matched_vars.contains(var)
                        && (k == 0 || toks.get(k.saturating_sub(1)) != Some(&WgslTok::Punct('.')))
                        && toks.get(k.saturating_add(1)) == Some(&WgslTok::Punct('.'))
                        && matches!(
                            toks.get(k.saturating_add(2)),
                            Some(WgslTok::Ident(f)) if *f == field
                        ) =>
                {
                    return true;
                }
                _ => {}
            }
            k = k.saturating_add(1);
        }
        i = k;
    }
    false
}

/// Returns `true` when comment-stripped WGSL tokens read shader time via
/// `nux.time`, `nux.dt`, `NuxPaint.time`, or `NuxFrag3d.time`.
fn detect_reads_time_toks(toks: &[WgslTok<'_>], meter: &Meter) -> bool {
    let mut i = 0usize;
    while i < toks.len() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if toks.get(i) == Some(&WgslTok::Ident("nux"))
            && (i == 0 || toks.get(i.saturating_sub(1)) != Some(&WgslTok::Punct('.')))
            && toks.get(i.saturating_add(1)) == Some(&WgslTok::Punct('.'))
            && matches!(toks.get(i.saturating_add(2)), Some(WgslTok::Ident("time" | "dt")))
        {
            return true;
        }
        i = i.saturating_add(1);
    }
    detect_param_field_access_toks(toks, &["NuxPaint", "NuxFrag3d"], "time", meter)
}

/// Conservatively returns `true` when `fn fs_material(...)` unconditionally
/// returns an unlit `NuxMaterialOut` constructed via `nux_unlit(...)` without
/// modifying `.unlit` or reassigning the returned variable to a non-unlit value.
fn detect_fs_material_unlit_toks(toks: &[WgslTok<'_>], meter: &Meter) -> bool {
    let mut i = 0usize;
    while i < toks.len() {
        meter.charge(1);
        if meter.out() {
            return false;
        }
        if toks.get(i) != Some(&WgslTok::Ident("fn"))
            || toks.get(i.saturating_add(1)) != Some(&WgslTok::Ident("fs_material"))
            || toks.get(i.saturating_add(2)) != Some(&WgslTok::Punct('('))
        {
            i = i.saturating_add(1);
            continue;
        }
        // Skip parameter list `(...)`.
        let mut j = i.saturating_add(3);
        let mut paren_depth = 1usize;
        while j < toks.len() && paren_depth > 0 {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            match toks.get(j) {
                Some(WgslTok::Punct('(')) => paren_depth = paren_depth.saturating_add(1),
                Some(WgslTok::Punct(')')) => paren_depth = paren_depth.saturating_sub(1),
                _ => {}
            }
            j = j.saturating_add(1);
        }
        // Advance to opening `{` of `fs_material` body.
        while j < toks.len() && toks.get(j) != Some(&WgslTok::Punct('{')) {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            j = j.saturating_add(1);
        }
        if j >= toks.len() {
            return false;
        }
        let mut unlit_vars: Vec<&str> = Vec::new();
        let mut tainted_vars: Vec<&str> = Vec::new();
        let mut saw_return = false;
        let mut brace_depth = 1usize;
        let mut k = j.saturating_add(1);
        while k < toks.len() && brace_depth > 0 {
            meter.charge(1);
            if meter.out() {
                return false;
            }
            match toks.get(k) {
                Some(WgslTok::Punct('{')) => brace_depth = brace_depth.saturating_add(1),
                Some(WgslTok::Punct('}')) => brace_depth = brace_depth.saturating_sub(1),
                Some(WgslTok::Ident(kw)) if matches!(*kw, "let" | "var" | "const") => {
                    if let Some(WgslTok::Ident(name)) = toks.get(k.saturating_add(1)) {
                        let mut m = k.saturating_add(2);
                        while m < toks.len()
                            && !matches!(toks.get(m), Some(WgslTok::Punct('=' | ';' | '{' | '}')))
                        {
                            meter.charge(1);
                            if meter.out() {
                                return false;
                            }
                            m = m.saturating_add(1);
                        }
                        if toks.get(m) == Some(&WgslTok::Punct('='))
                            && toks.get(m.saturating_add(1)) != Some(&WgslTok::Punct('='))
                        {
                            let rhs_is_unlit_call =
                                toks.get(m.saturating_add(1)) == Some(&WgslTok::Ident("nux_unlit"))
                                    && toks.get(m.saturating_add(2)) == Some(&WgslTok::Punct('('));
                            let rhs_is_unlit_var = matches!(
                                toks.get(m.saturating_add(1)),
                                Some(WgslTok::Ident(rhs))
                                    if toks.get(m.saturating_add(2)) == Some(&WgslTok::Punct(';'))
                                        && unlit_vars.contains(rhs)
                                        && !tainted_vars.contains(rhs)
                            );
                            if (rhs_is_unlit_call || rhs_is_unlit_var)
                                && !tainted_vars.contains(name)
                                && !unlit_vars.contains(name)
                            {
                                unlit_vars.push(name);
                            }
                        }
                    }
                }
                Some(WgslTok::Ident("return")) => {
                    saw_return = true;
                    let is_direct_unlit = if toks.get(k.saturating_add(1))
                        == Some(&WgslTok::Ident("nux_unlit"))
                        && toks.get(k.saturating_add(2)) == Some(&WgslTok::Punct('('))
                    {
                        let mut p = k.saturating_add(3);
                        let mut pd = 1usize;
                        while p < toks.len() && pd > 0 {
                            meter.charge(1);
                            if meter.out() {
                                return false;
                            }
                            match toks.get(p) {
                                Some(WgslTok::Punct('(')) => pd = pd.saturating_add(1),
                                Some(WgslTok::Punct(')')) => pd = pd.saturating_sub(1),
                                _ => {}
                            }
                            p = p.saturating_add(1);
                        }
                        pd == 0 && toks.get(p) == Some(&WgslTok::Punct(';'))
                    } else {
                        false
                    };
                    let is_unlit_var = matches!(
                        toks.get(k.saturating_add(1)),
                        Some(WgslTok::Ident(ret_var))
                            if toks.get(k.saturating_add(2)) == Some(&WgslTok::Punct(';'))
                                && unlit_vars.contains(ret_var)
                                && !tainted_vars.contains(ret_var)
                    );
                    if !is_direct_unlit && !is_unlit_var {
                        return false;
                    }
                }
                Some(WgslTok::Ident(var))
                    if unlit_vars.contains(var)
                        && (k == 0
                            || !matches!(
                                toks.get(k.saturating_sub(1)),
                                Some(WgslTok::Punct('.' | '='))
                                    | Some(WgslTok::Ident("let" | "var" | "const" | "return"))
                            )) =>
                {
                    let writes_unlit_field =
                        toks.get(k.saturating_add(1)) == Some(&WgslTok::Punct('.'))
                            && toks.get(k.saturating_add(2)) == Some(&WgslTok::Ident("unlit"))
                            && toks.get(k.saturating_add(3)) == Some(&WgslTok::Punct('='))
                            && toks.get(k.saturating_add(4)) != Some(&WgslTok::Punct('='));
                    let reassigns_non_unlit =
                        toks.get(k.saturating_add(1)) == Some(&WgslTok::Punct('='))
                            && toks.get(k.saturating_add(2)) != Some(&WgslTok::Punct('='))
                            && !(toks.get(k.saturating_add(2))
                                == Some(&WgslTok::Ident("nux_unlit"))
                                && toks.get(k.saturating_add(3)) == Some(&WgslTok::Punct('(')));
                    if (writes_unlit_field || reassigns_non_unlit) && !tainted_vars.contains(var) {
                        tainted_vars.push(var);
                    }
                }
                _ => {}
            }
            k = k.saturating_add(1);
        }
        return saw_return;
    }
    false
}

/// Reads a Primer `.wgsl` hook file into a [`WgslAnalysis`], using the default
/// linear work budget for `source`.
pub fn analyze(source: &str) -> WgslAnalysis {
    let meter = Meter::new(crate::check::meter::budget(source.len()));
    read(source, &meter)
}

/// Reads a Primer `.wgsl` hook file into a [`WgslAnalysis`].
/// Stops immediately if `meter.out()` trips.
pub(crate) fn read(source: &str, meter: &Meter) -> WgslAnalysis {
    let mut out = WgslAnalysis::default();
    let mut in_inputs = false;
    let mut inputs_brace_depth = 0usize;
    let mut block_comment_depth = 0usize;
    let mut saw_material3d_directive = false;
    let mut saw_material3d_unlit_directive = false;
    let mut pending = PendingAnnotation::default();
    let mut pending_decl = String::new();
    let mut pending_decl_line = 1usize;
    let mut pending_decl_len = 1usize;

    for (zero_line, raw_line) in source.lines().enumerate() {
        meter.charge(1);
        if meter.out() {
            return WgslAnalysis::default();
        }
        let line_no = zero_line.saturating_add(1);
        let trimmed = raw_line.trim();

        // Track multi-line block comments coarsely across lines.
        if block_comment_depth > 0 {
            if trimmed.contains("*/") {
                block_comment_depth = block_comment_depth.saturating_sub(1);
            }
            continue;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                block_comment_depth = block_comment_depth.saturating_add(1);
            }
            continue;
        }

        // Handle `///` doc directives inside `struct Inputs`.
        if in_inputs && inputs_brace_depth > 0
            && let Some(doc) = trimmed.strip_prefix("///")
        {
            pending.has_any = true;
            for token in doc.split_whitespace() {
                meter.charge(1);
                if meter.out() {
                    return WgslAnalysis::default();
                }
                if token == "color" {
                    pending.is_color = true;
                } else if token == "bool" {
                    pending.is_bool = true;
                } else if let Some(val) = token.strip_prefix("default=") {
                    match parse_default(val, meter) {
                        Ok((vals, is_hex, is_bool)) => {
                            pending.default = Some(vals);
                            if is_hex {
                                pending.is_color = true;
                            }
                            if is_bool {
                                pending.is_bool = true;
                            }
                        }
                        Err(detail) => {
                            out.problems.push(WgslProblem::BadAnnotation {
                                span: line_span(line_no, 1, raw_line.len().saturating_add(1)),
                                detail,
                            });
                        }
                    }
                } else if let Some(val) = token.strip_prefix("range=") {
                    match parse_range(val) {
                        Ok(r) => pending.range = Some(r),
                        Err(detail) => {
                            out.problems.push(WgslProblem::BadAnnotation {
                                span: line_span(line_no, 1, raw_line.len().saturating_add(1)),
                                detail,
                            });
                        }
                    }
                } else {
                    out.problems.push(WgslProblem::BadAnnotation {
                        span: line_span(line_no, 1, raw_line.len().saturating_add(1)),
                        detail: format!("unknown Inputs directive `{token}`"),
                    });
                }
            }
            continue;
        }

        // Handle `/// @pass ... reads=<...>` and `/// @hook material3d ...`
        // directives outside `struct Inputs`.
        if !in_inputs
            && let Some(doc) = trimmed.strip_prefix("///")
        {
            let doc = doc.trim_start();
            if let Some(after_hook) = doc.strip_prefix("@hook")
                && after_hook.bytes().next().is_some_and(|b| b.is_ascii_whitespace())
            {
                let mut parts = after_hook.split_whitespace();
                if parts.next() == Some("material3d") {
                    saw_material3d_directive = true;
                    for opt in parts {
                        meter.charge(1);
                        if meter.out() {
                            return WgslAnalysis::default();
                        }
                        if opt == "unlit" {
                            saw_material3d_unlit_directive = true;
                        }
                    }
                }
            }
            if let Some(after_pass) = doc.strip_prefix("@pass")
                && after_pass.bytes().next().is_some_and(|b| b.is_ascii_whitespace())
            {
                for token in after_pass.split_whitespace() {
                    meter.charge(1);
                    if meter.out() {
                        return WgslAnalysis::default();
                    }
                    if let Some(raw_reads) = token.strip_prefix("reads=") {
                        for part in raw_reads.split(',') {
                            let target = part.trim();
                            if let Some(base) = target.strip_suffix(".prev")
                                && !base.is_empty()
                            {
                                out.references_prev = true;
                            } else if target == "nux_prev" {
                                out.references_prev = true;
                            } else if target == "nux_layer" {
                                out.references_layer = true;
                            }
                        }
                    }
                }
            }
            continue;
        }

        let code = strip_line_comment(raw_line).trim();
        if code.is_empty() {
            continue;
        }

        // Track hook entry points and Group 0 texture references.
        if code.contains("@vertex") {
            out.has_vertex_entry = true;
        }
        if code.contains("@fragment") {
            out.has_fragment_entry = true;
        }
        if contains_ident(code, "fn", meter) && contains_ident(code, "paint", meter) {
            out.has_paint_fn = true;
        }
        if contains_ident(code, "nux_layer", meter) {
            out.references_layer = true;
        }
        if contains_ident(code, "nux_prev", meter) {
            out.references_prev = true;
        }

        // Detect reserved struct redeclarations.
        if let Some(after_struct) = code.strip_prefix("struct ") {
            let struct_name = after_struct
                .trim_start()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if matches!(
                struct_name,
                "NuxFrame"
                    | "NuxVert"
                    | "NuxPaint"
                    | "NuxPaintMeta"
                    | "NuxScene3d"
                    | "NuxVert3d"
                    | "NuxFrag3d"
                    | "NuxMaterialOut"
                    | "NuxLight3d"
            ) {
                out.problems.push(WgslProblem::ReservedStructRedeclared {
                    span: line_span(line_no, 1, raw_line.len().saturating_add(1)),
                    name: struct_name.to_owned(),
                });
            }
            if struct_name == "Inputs" {
                in_inputs = true;
                if let Some(open_pos) = code.find('{') {
                    inputs_brace_depth = 1;
                    let after_open = code.get(open_pos.saturating_add(1)..).unwrap_or("");
                    let (inline_body, closes_here) = match after_open.find('}') {
                        Some(close_pos) => (after_open.get(..close_pos).unwrap_or(""), true),
                        None => (after_open, false),
                    };
                    parse_inputs_body_fragment(
                        inline_body,
                        line_no,
                        raw_line.len(),
                        &mut pending,
                        &mut out,
                        meter,
                    );
                    if meter.out() {
                        return WgslAnalysis::default();
                    }
                    if closes_here {
                        in_inputs = false;
                        inputs_brace_depth = 0;
                        pending = PendingAnnotation::default();
                    }
                }
                continue;
            }
        }

        if in_inputs {
            if inputs_brace_depth == 0 {
                if let Some(open_pos) = code.find('{') {
                    inputs_brace_depth = 1;
                    let after_open = code.get(open_pos.saturating_add(1)..).unwrap_or("");
                    let (inline_body, closes_here) = match after_open.find('}') {
                        Some(close_pos) => (after_open.get(..close_pos).unwrap_or(""), true),
                        None => (after_open, false),
                    };
                    parse_inputs_body_fragment(
                        inline_body,
                        line_no,
                        raw_line.len(),
                        &mut pending,
                        &mut out,
                        meter,
                    );
                    if meter.out() {
                        return WgslAnalysis::default();
                    }
                    if closes_here {
                        in_inputs = false;
                        inputs_brace_depth = 0;
                        pending = PendingAnnotation::default();
                    }
                }
                continue;
            }
            let (body_part, closes_here) = match code.find('}') {
                Some(close_pos) => (code.get(..close_pos).unwrap_or(""), true),
                None => (code, false),
            };
            parse_inputs_body_fragment(
                body_part,
                line_no,
                raw_line.len(),
                &mut pending,
                &mut out,
                meter,
            );
            if meter.out() {
                return WgslAnalysis::default();
            }
            if closes_here {
                in_inputs = false;
                inputs_brace_depth = 0;
                pending = PendingAnnotation::default();
            }
            continue;
        }

        // Detect Group 1 sampled texture declarations across single or multiple lines
        // (`@group(1) @binding(1..=7) var name: texture_2d<f32>;`).
        if pending_decl.is_empty() {
            pending_decl_line = line_no;
            pending_decl_len = raw_line.len();
        } else {
            pending_decl.push(' ');
        }
        pending_decl.push_str(code);
        while let Some(semi) = pending_decl.find(';') {
            let stmt = pending_decl[..semi].trim();
            if stmt.contains("texture_2d") && stmt.contains("@group") && stmt.contains("@binding") {
                let compact: String = stmt.chars().filter(|c| !c.is_ascii_whitespace()).collect();
                if (compact.contains("@group(1)") || compact.contains("@group(1u)"))
                    && let Some(after_b) = compact.split("@binding(").nth(1)
                    && let Some((b_raw, _)) = after_b.split_once(')')
                    && let Ok(binding) = b_raw.trim_end_matches(['u', 'i']).parse::<u8>()
                    && (1..=7).contains(&binding)
                    && let Some(after_var) = stmt.split("var ").nth(1)
                    && let Some((name_part, _)) = after_var.split_once(':')
                {
                    let name = name_part.trim();
                    if !name.is_empty() {
                        out.textures.push(WgslTexture {
                            name: name.to_owned(),
                            binding,
                            span: line_span(pending_decl_line, 1, pending_decl_len.saturating_add(1)),
                        });
                    }
                }
            }
            let rest = pending_decl[semi + 1..].trim_start().to_owned();
            pending_decl = rest;
            pending_decl_line = line_no;
            pending_decl_len = raw_line.len();
        }
        if pending_decl.contains('{') || pending_decl.contains('}') {
            pending_decl.clear();
        }
    }

    let stripped = strip_wgsl_comments(source, meter);
    if !meter.out() {
        out.has_material3d_fn = has_fn_decl(&stripped, "fs_material", meter);
        out.has_material3d_vertex_fn = has_fn_decl(&stripped, "vs_material", meter);
    }
    out.is_material3d_hook = out.has_material3d_fn || saw_material3d_directive;
    if !meter.out() {
        let toks = tokenize_wgsl(&stripped, meter);
        if !meter.out() {
            if out.has_paint_fn {
                out.references_stroke_uv =
                    detect_param_field_access_toks(&toks, &["NuxPaint"], "stroke_uv", meter);
            }
            if !meter.out() {
                out.references_time = detect_reads_time_toks(&toks, meter);
            }
            if !meter.out() && out.is_material3d_hook {
                out.material3d_unlit = saw_material3d_unlit_directive
                    || (out.has_material3d_fn && detect_fs_material_unlit_toks(&toks, meter));
            }
        }
    }
    if !meter.out() && !out.is_material3d_hook {
        crate::wgsl_alpha::check(source, meter, &mut out.problems);
    }

    out
}

fn strip_leading_wgsl_attributes(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        let Some(after_at) = s.strip_prefix('@') else {
            return s;
        };
        let ident_len = after_at
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if ident_len == 0 {
            return s;
        }
        let rest = after_at.get(ident_len..).unwrap_or("").trim_start();
        if let Some(after_lparen) = rest.strip_prefix('(') {
            let mut depth = 1u32;
            let mut consumed = 0usize;
            for (idx, ch) in after_lparen.char_indices() {
                match ch {
                    '(' => depth = depth.saturating_add(1),
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            consumed = idx.saturating_add(1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                return s;
            }
            s = after_lparen.get(consumed..).unwrap_or("");
        } else {
            s = rest;
        }
    }
}

/// Split comma-separated field declarations inside `struct Inputs { ... }`
/// while ignoring commas inside `(...)` or `<...>`.
fn parse_inputs_body_fragment(
    fragment: &str,
    line_no: usize,
    raw_line_len: usize,
    pending: &mut PendingAnnotation,
    out: &mut WgslAnalysis,
    meter: &Meter,
) {
    let trimmed = fragment.trim();
    if trimmed.is_empty() || (trimmed.starts_with('@') && !trimmed.contains(':')) {
        return;
    }
    let mut parts = Vec::new();
    let mut angle_depth = 0u32;
    let mut paren_depth = 0u32;
    let mut start = 0usize;
    for (idx, ch) in trimmed.char_indices() {
        meter.charge(1);
        if meter.out() {
            return;
        }
        match ch {
            '<' => angle_depth = angle_depth.saturating_add(1),
            '>' => angle_depth = angle_depth.saturating_sub(1),
            '(' => paren_depth = paren_depth.saturating_add(1),
            ')' => paren_depth = paren_depth.saturating_sub(1),
            ',' if angle_depth == 0 && paren_depth == 0 => {
                if let Some(piece) = trimmed.get(start..idx) {
                    let piece = piece.trim();
                    if !piece.is_empty() {
                        parts.push(piece);
                    }
                }
                start = idx.saturating_add(1);
            }
            _ => {}
        }
    }
    if let Some(tail) = trimmed.get(start..) {
        let tail = tail.trim();
        if !tail.is_empty() {
            parts.push(tail);
        }
    }

    for part in parts {
        let Some((lhs, rhs)) = part.split_once(':') else {
            continue;
        };
        let name = strip_leading_wgsl_attributes(lhs).trim();
        let span = line_span(line_no, 1, raw_line_len.saturating_add(1));
        let ann = std::mem::take(pending);
        if name.is_empty() {
            continue;
        }
        if name.starts_with("nux_") {
            out.problems.push(WgslProblem::ReservedFieldName {
                span,
                name: name.to_owned(),
            });
            continue;
        }
        if let Some(&prev_idx) = out.input_index.get(name) {
            let first = out.inputs.get(prev_idx).map_or(span, |item| item.span);
            out.problems.push(WgslProblem::DuplicateInput {
                span,
                name: name.to_owned(),
                first,
            });
            continue;
        }
        match parse_wgsl_field_type(rhs, ann.is_color, ann.is_bool) {
            Ok(kind) => {
                if ann.is_color && kind != WgslInputKind::Color {
                    out.problems.push(WgslProblem::ColorOnNonVec4 {
                        span,
                        name: name.to_owned(),
                        found: rhs.trim().trim_end_matches(',').to_owned(),
                    });
                    continue;
                }
                if let (Some(def), Some((lo, hi))) = (ann.default, ann.range) {
                    let mut bad = false;
                    for (c, &val) in def.iter().take(kind.component_count()).enumerate() {
                        meter.charge(1);
                        if meter.out() {
                            return;
                        }
                        if val < lo || val > hi {
                            out.problems.push(WgslProblem::DefaultOutOfRange {
                                span,
                                name: name.to_owned(),
                                detail: format!(
                                    "default component {c} ({val}) is outside {lo}..{hi}"
                                ),
                            });
                            bad = true;
                            break;
                        }
                    }
                    if bad {
                        continue;
                    }
                }
                let idx = out.inputs.len();
                out.input_index.insert(name.to_owned(), idx);
                out.inputs.push(WgslInput {
                    name: name.to_owned(),
                    kind,
                    default: ann.default,
                    range: ann.range,
                    span,
                });
            }
            Err(found) => {
                out.problems.push(WgslProblem::UnsupportedFieldType {
                    span,
                    name: name.to_owned(),
                    found,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_inputs_annotations_and_textures() {
        let src = r#"
@group(1) @binding(1) var art: texture_2d<f32>;

struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// color default=#2288cc
    tint: vec4<f32>,
    offset: vec2<f32>,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(art, art_sampler, in.uv + input.offset) * input.tint;
}
"#;
        let res = analyze(src);
        assert!(res.problems.is_empty());
        assert!(res.has_fragment_entry);
        assert!(!res.has_vertex_entry);
        assert_eq!(res.inputs.len(), 3);
        let speed = res.input_by_name("speed").cloned();
        assert!(speed.is_some());
        assert_eq!(res.inputs.first().map(|f| f.kind), Some(WgslInputKind::F32));
        assert_eq!(
            res.inputs.first().and_then(|f| f.range),
            Some((0.0, 3.0))
        );
        assert_eq!(
            res.inputs.get(1).map(|f| f.kind),
            Some(WgslInputKind::Color)
        );
        assert_eq!(
            res.inputs.get(2).map(|f| f.kind),
            Some(WgslInputKind::Vec2)
        );
        assert_eq!(res.textures.len(), 1);
        assert_eq!(
            res.textures.first().map(|t| (t.name.as_str(), t.binding)),
            Some(("art", 1))
        );
    }

    #[test]
    fn detects_paint_fn_and_layer_references() {
        let paint_src = r#"
fn paint(c: NuxPaint) -> vec4<f32> {
    return vec4<f32>(c.uv, 0.0, 1.0);
}
"#;
        let res = analyze(paint_src);
        assert!(res.has_paint_fn);
        assert!(!res.has_fragment_entry);
        assert!(res.problems.is_empty());

        let effect_src = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv);
}
"#;
        let eff = analyze(effect_src);
        assert!(eff.references_layer);
        assert!(!eff.references_prev);
        assert!(eff.problems.is_empty());

        let feedback_multipass_src = r#"
/// @pass sim reads=sim.prev
@fragment
fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim_prev, sim_prev_sampler, in.uv);
}

/// @pass display reads=sim
@fragment
fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim, sim_sampler, in.uv);
}
"#;
        let mp = analyze(feedback_multipass_src);
        assert!(mp.has_fragment_entry);
        assert!(mp.references_prev);
        assert!(!mp.references_layer);
        assert!(mp.problems.is_empty());
    }

    #[test]
    fn reports_bad_inputs_contracts() {
        let src = r#"
struct NuxFrame { x: f32 }
struct Inputs {
    /// color
    bad_color: f32,
    /// default=5.0 range=0..1
    out_of_range: f32,
    nux_private: f32,
    bad_mat: mat4x4<f32>,
}
"#;
        let res = analyze(src);
        assert!(res
            .problems
            .iter()
            .any(|p| matches!(p, WgslProblem::ReservedStructRedeclared { name, .. } if name == "NuxFrame")));
        assert!(res
            .problems
            .iter()
            .any(|p| matches!(p, WgslProblem::ColorOnNonVec4 { name, .. } if name == "bad_color")));
        assert!(res
            .problems
            .iter()
            .any(|p| matches!(p, WgslProblem::DefaultOutOfRange { name, .. } if name == "out_of_range")));
        assert!(res
            .problems
            .iter()
            .any(|p| matches!(p, WgslProblem::ReservedFieldName { name, .. } if name == "nux_private")));
        assert!(res
            .problems
            .iter()
            .any(|p| matches!(p, WgslProblem::UnsupportedFieldType { name, .. } if name == "bad_mat")));
    }

    #[test]
    fn detects_material3d_hook_with_inputs_and_vertex_hook() {
        let src = r#"
/// @hook material3d alpha=blend double_sided
@group(1) @binding(1) var noise_tex: texture_2d<f32>;

struct Inputs {
    /// default=0.0 range=0..1
    dissolve: f32,
    /// color default=#38bdf8
    edge_color: vec4<f32>,
}

fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position.y += sin(v.position.x * 4.0 + nux.time * 3.0) * 0.05;
    return out;
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    let n = textureSample(noise_tex, noise_tex_sampler, in.uv).r;
    var mat = nux_pbr_default(in);
    mat.emissive += input.edge_color.rgb * step(input.dissolve, n);
    return mat;
}
"#;
        let res = analyze(src);
        assert!(res.problems.is_empty(), "{:?}", res.problems);
        assert!(res.is_material3d_hook);
        assert!(res.has_material3d_fn);
        assert!(res.has_material3d_vertex_fn);
        assert!(!res.has_vertex_entry);
        assert!(!res.has_fragment_entry);
        assert!(!res.has_paint_fn);
        assert_eq!(res.inputs.len(), 2);
        let dissolve = res.input_by_name("dissolve");
        assert!(dissolve.is_some());
        assert_eq!(dissolve.map(|f| f.kind), Some(WgslInputKind::F32));
        assert_eq!(dissolve.and_then(|f| f.range), Some((0.0, 1.0)));
        let edge_color = res.input_by_name("edge_color");
        assert_eq!(edge_color.map(|f| f.kind), Some(WgslInputKind::Color));
        assert_eq!(res.textures.len(), 1);
        assert_eq!(
            res.textures.first().map(|t| (t.name.as_str(), t.binding)),
            Some(("noise_tex", 1))
        );
    }

    #[test]
    fn detects_material3d_hook_by_fn_or_directive_only() {
        let fn_only = r#"
struct Inputs {
    /// range=0..2
    glow: f32,
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    return nux_unlit(vec3<f32>(input.glow), 1.0);
}
"#;
        let res = analyze(fn_only);
        assert!(res.problems.is_empty(), "{:?}", res.problems);
        assert!(res.is_material3d_hook);
        assert!(res.has_material3d_fn);
        assert!(!res.has_material3d_vertex_fn);

        let directive_only = r#"
/// @hook material3d
struct Inputs {
    tint: vec4<f32>,
}
"#;
        let res_dir = analyze(directive_only);
        assert!(res_dir.problems.is_empty(), "{:?}", res_dir.problems);
        assert!(res_dir.is_material3d_hook);
        assert!(!res_dir.has_material3d_fn);
        assert!(!res_dir.has_material3d_vertex_fn);

        let surface_with_comments = r#"
// fn fs_material(in: NuxFrag3d) -> NuxMaterialOut
/*
/// @hook material3d
fn vs_material(v: NuxVert3d) -> NuxVert3d { return v; }
*/
fn fs_material_helper(x: f32) -> f32 { return x; }
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(fs_material_helper(in.uv.x), 0.0, 0.0, 1.0);
}
"#;
        let res_surf = analyze(surface_with_comments);
        assert!(res_surf.problems.is_empty(), "{:?}", res_surf.problems);
        assert!(!res_surf.is_material3d_hook);
        assert!(!res_surf.has_material3d_fn);
        assert!(!res_surf.has_material3d_vertex_fn);
        assert!(res_surf.has_fragment_entry);

        let multiline_mat = r#"
fn
  vs_material /* vertex hook */
(
    v: NuxVert3d,
) -> NuxVert3d {
    return v;
}

fn fs_material
(
    in: NuxFrag3d,
) -> NuxMaterialOut {
    return nux_pbr_default(in);
}
"#;
        let res_multi = analyze(multiline_mat);
        assert!(res_multi.problems.is_empty(), "{:?}", res_multi.problems);
        assert!(res_multi.is_material3d_hook);
        assert!(res_multi.has_material3d_fn);
        assert!(res_multi.has_material3d_vertex_fn);
        assert!(!res_multi.material3d_unlit);
        assert!(!res_multi.references_time);
    }

    #[test]
    fn detects_material3d_unlit_and_reads_time() {
        // 1. Direct `return nux_unlit(...)` + `in.time` on `NuxFrag3d`.
        let unlit_direct = r#"
/// @hook material3d alpha=blend
struct Inputs {
    /// default=0.8 range=0..1
    opacity: f32,
}
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    let pulse = 0.5 + 0.5 * sin(in.time * 2.0);
    return nux_unlit(vec3<f32>(0.1, pulse, 1.0), input.opacity);
}
"#;
        let r1 = analyze(unlit_direct);
        assert!(r1.problems.is_empty(), "{:?}", r1.problems);
        assert!(r1.is_material3d_hook);
        assert!(r1.has_material3d_fn);
        assert!(!r1.has_material3d_vertex_fn);
        assert!(r1.material3d_unlit);
        assert!(r1.references_time);

        // 2. Local var from `nux_unlit(...)` with `.alpha` tweak stays unlit; modifying `.unlit` taints it.
        let unlit_local = r#"
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_unlit(vec3<f32>(1.0, 0.5, 0.2), 1.0);
    mat.alpha = 0.75;
    return mat;
}
"#;
        let r2 = analyze(unlit_local);
        assert!(r2.material3d_unlit);
        assert!(!r2.references_time);

        let tainted_unlit = r#"
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_unlit(vec3<f32>(1.0, 0.5, 0.2), 1.0);
    mat.unlit = 0.0;
    return mat;
}
"#;
        let r3 = analyze(tainted_unlit);
        assert!(!r3.material3d_unlit);

        // 3. `/// @hook material3d unlit` directive marks unlit even with `nux_pbr_default`.
        let directive_unlit = r#"
/// @hook material3d alpha=blend unlit double_sided
fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position.y += sin(nux.time) * 0.05;
    return out;
}
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    return nux_pbr_default(in);
}
"#;
        let r4 = analyze(directive_unlit);
        assert!(r4.is_material3d_hook);
        assert!(r4.has_material3d_vertex_fn);
        assert!(r4.material3d_unlit);
        assert!(r4.references_time);

        // 4. Static PBR with commented `nux.time` and unrelated `input.time` must NOT report time or unlit.
        let static_pbr = r#"
/// @hook material3d
struct Inputs {
    /// default=1.0 range=0..10
    time: f32,
}
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    // nux.time and in.time in comments are ignored
    var mat = nux_pbr_default(in);
    mat.roughness = clamp(input.time * 0.1, 0.0, 1.0);
    return mat;
}
"#;
        let r5 = analyze(static_pbr);
        assert!(r5.is_material3d_hook);
        assert!(!r5.material3d_unlit);
        assert!(!r5.references_time);

        // 5. Paint hook reading `c.time` reports `references_time == true`.
        let paint_time = r#"
fn paint(c: NuxPaint) -> vec4<f32> {
    let alias = c;
    return vec4<f32>(sin(alias.time), 0.0, 0.0, 1.0);
}
"#;
        let r6 = analyze(paint_time);
        assert!(r6.has_paint_fn);
        assert!(!r6.is_material3d_hook);
        assert!(!r6.material3d_unlit);
        assert!(r6.references_time);

        // 6. Float literal + operator immediately before `f.time` or `nux.time`
        //    (e.g. `14.0 - f.time`, `0.5 * nux.time`) must still detect `references_time`.
        let float_before_time = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(f);
    let rings = 0.5 + 0.5 * sin(length(f.world_pos.xz) * 14.0 - f.time * 2.5);
    mat.emissive = vec3<f32>(rings);
    return mat;
}
"#;
        let r7 = analyze(float_before_time);
        assert!(r7.is_material3d_hook);
        assert!(r7.references_time, "expected `14.0 - f.time` to set references_time=true");

        let float_before_nux_time = r#"
@fragment
fn fs_main(v: NuxVert) -> @location(0) vec4<f32> {
    let wave = sin(1.0 + 0.5 * nux.time);
    return vec4<f32>(wave, 0.0, 0.0, 1.0);
}
"#;
        let r8 = analyze(float_before_nux_time);
        assert!(r8.references_time, "expected `0.5 * nux.time` to set references_time=true");
    }
}
