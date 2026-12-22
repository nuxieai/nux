//! Strict iterative RFC 8259 JSON validator and lightweight DOM parser
//! rejecting duplicate object member names, UTF-8 BOMs, embedded NUL bytes,
//! excessive nesting depth, out-of-range numbers, and non-canonical `version`
//! number tokens (`^[1-9][0-9]*$` in `1..=2^53 - 1`).

use std::collections::HashMap;

/// Maximum JSON container nesting depth accepted by `nux-bundle-verify`.
pub const MAX_JSON_DEPTH: usize = 64;

/// Maximum IEEE-754 safe integer (`2^53 - 1`), matching cross-SDK JS/TS limits.
pub const MAX_SAFE_JSON_INTEGER: u64 = 9_007_199_254_740_991;

/// Lightweight JSON object preserving source key order with O(1) lookup via
/// the shared `HashMap<String, u32>` index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonObject {
    index: HashMap<String, u32>,
    entries: Vec<(String, JsonValue)>,
}

impl JsonObject {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        let &slot = self.index.get(key)?;
        self.entries.get(slot as usize).map(|(_, value)| value)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn entries(&self) -> &[(String, JsonValue)] {
        &self.entries
    }
}

/// Lightweight JSON value parsed by [`parse_strict_json`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    U64(u64),
    I64(i64),
    NumberOther(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(JsonObject),
}

impl JsonValue {
    pub fn as_object(&self) -> Option<&JsonObject> {
        match self {
            Self::Object(obj) => Some(obj),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(arr) => Some(arr),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::U64(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::I64(n) => Some(*n),
            Self::U64(n) => i64::try_from(*n).ok(),
            _ => None,
        }
    }

    pub(crate) fn is_boolean(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    pub(crate) fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    /// Serializes `self` as deterministic compact JSON with sorted object keys,
    /// failing closed if the encoded byte length exceeds `max_bytes`.
    pub fn to_canonical_json_bounded(&self, max_bytes: usize) -> Result<String, String> {
        let mut out = String::new();
        write_canonical_json(self, &mut out, max_bytes, 0)?;
        Ok(out)
    }
}

fn write_canonical_json(
    value: &JsonValue,
    out: &mut String,
    max_bytes: usize,
    depth: usize,
) -> Result<(), String> {
    use std::fmt::Write as _;
    if depth > MAX_JSON_DEPTH {
        return Err("JSON nesting depth exceeds limit".to_owned());
    }
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::U64(n) => {
            let _ = write!(out, "{n}");
        }
        JsonValue::I64(n) => {
            let _ = write!(out, "{n}");
        }
        JsonValue::NumberOther(raw) => out.push_str(raw),
        JsonValue::String(s) => out.push_str(&json_escape_string(s)),
        JsonValue::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out, max_bytes, depth.saturating_add(1))?;
            }
            out.push(']');
        }
        JsonValue::Object(obj) => {
            let mut sorted: Vec<(&str, &JsonValue)> = obj
                .entries()
                .iter()
                .map(|(k, v)| (k.as_str(), v))
                .collect();
            sorted.sort_by(|(a, _), (b, _)| a.cmp(b));
            out.push('{');
            for (idx, (key, val)) in sorted.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&json_escape_string(key));
                out.push(':');
                if out.len() > max_bytes {
                    return Err(format!("canonical JSON exceeds {max_bytes} bytes"));
                }
                write_canonical_json(val, out, max_bytes, depth.saturating_add(1))?;
            }
            out.push('}');
        }
    }
    if out.len() > max_bytes {
        return Err(format!("canonical JSON exceeds {max_bytes} bytes"));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjState {
    StartOrEnd,
    ExpectKey,
    ExpectColon,
    ExpectValue,
    AfterValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArrState {
    StartOrEnd,
    ExpectValue,
    AfterValue,
}

enum Frame {
    Object {
        keys: HashMap<String, u32>,
        entries: Vec<(String, JsonValue)>,
        pending_slot: Option<usize>,
        state: ObjState,
        is_root: bool,
        pending_version: bool,
    },
    Array {
        items: Vec<JsonValue>,
        state: ArrState,
    },
}

#[derive(Clone, Copy)]
struct ParseOptions {
    check_top_level_version: bool,
    build_dom: bool,
    allow_duplicate_keys: bool,
    max_depth: usize,
}

/// Strictly validates UTF-8 JSON bytes against RFC 8259 grammar, rejecting
/// UTF-8 BOMs, embedded NULs, duplicate object keys (after Unicode unescaping),
/// excessive nesting depth, and — when `check_top_level_version` is `true` —
/// top-level `"version"` values that do not match `^[1-9][0-9]*$`
/// within `1..=9_007_199_254_740_991`.
pub fn validate_strict_json(
    bytes: &[u8],
    check_top_level_version: bool,
) -> Result<(), String> {
    let _ = parse_json_inner(
        bytes,
        ParseOptions {
            check_top_level_version,
            build_dom: false,
            allow_duplicate_keys: false,
            max_depth: MAX_JSON_DEPTH,
        },
    )?;
    Ok(())
}

/// Strictly validates and parses UTF-8 JSON bytes into a [`JsonValue`] in a
/// single iterative pass.
pub fn parse_strict_json(
    bytes: &[u8],
    check_top_level_version: bool,
) -> Result<JsonValue, String> {
    parse_json_inner(
        bytes,
        ParseOptions {
            check_top_level_version,
            build_dom: true,
            allow_duplicate_keys: false,
            max_depth: MAX_JSON_DEPTH,
        },
    )
}

/// Leniently parses UTF-8 JSON bytes into a [`JsonValue`] for schema/ownership
/// detection (matching `serde_json::from_str::<Value>`: duplicate keys overwrite
/// with last-value-wins and at most 127 nested containers are accepted because
/// `serde_json` decrements its 128-depth budget before checking for zero).
pub(crate) fn parse_lenient_json(bytes: &[u8]) -> Result<JsonValue, String> {
    parse_json_inner(
        bytes,
        ParseOptions {
            check_top_level_version: false,
            build_dom: true,
            allow_duplicate_keys: true,
            max_depth: 127,
        },
    )
}

fn parse_json_inner(bytes: &[u8], opts: ParseOptions) -> Result<JsonValue, String> {
    if bytes.is_empty() {
        return Err("JSON payload is empty".to_owned());
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err("UTF-8 BOM is not allowed in canonical JSON".to_owned());
    }
    if bytes.contains(&0x00) {
        return Err("embedded NUL byte is not allowed in JSON".to_owned());
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err("JSON payload is not valid UTF-8".to_owned());
    }

    let mut pos = 0usize;
    skip_ws(bytes, &mut pos);
    let mut stack: Vec<Frame> = Vec::new();
    let mut root_value: Option<JsonValue> = None;
    let mut expect_root_value = true;

    loop {
        if expect_root_value {
            expect_root_value = false;
            consume_value(bytes, &mut pos, &mut stack, &mut root_value, true, false, opts)?;
            if stack.is_empty() {
                break;
            }
            continue;
        }

        skip_ws(bytes, &mut pos);
        let Some(top) = stack.last_mut() else {
            break;
        };
        match top {
            Frame::Object {
                keys,
                entries,
                pending_slot,
                state,
                is_root,
                pending_version,
            } => match *state {
                ObjState::StartOrEnd => {
                    if peek(bytes, pos) == Some(b'}') {
                        pos = pos.saturating_add(1);
                        let closed = pop_object(&mut stack, opts.build_dom);
                        attach_value(&mut stack, &mut root_value, closed, opts.build_dom);
                    } else {
                        let key = parse_json_string(bytes, &mut pos)?;
                        insert_object_key(
                            keys,
                            entries,
                            pending_slot,
                            key,
                            opts.check_top_level_version && *is_root,
                            pending_version,
                            opts,
                        )?;
                        *state = ObjState::ExpectColon;
                    }
                }
                ObjState::ExpectKey => {
                    let key = parse_json_string(bytes, &mut pos)?;
                    insert_object_key(
                        keys,
                        entries,
                        pending_slot,
                        key,
                        opts.check_top_level_version && *is_root,
                        pending_version,
                        opts,
                    )?;
                    *state = ObjState::ExpectColon;
                }
                ObjState::ExpectColon => {
                    if peek(bytes, pos) != Some(b':') {
                        return Err("expected `:` after JSON object key".to_owned());
                    }
                    pos = pos.saturating_add(1);
                    *state = ObjState::ExpectValue;
                }
                ObjState::ExpectValue => {
                    let check_version = *pending_version;
                    *pending_version = false;
                    *state = ObjState::AfterValue;
                    consume_value(
                        bytes,
                        &mut pos,
                        &mut stack,
                        &mut root_value,
                        false,
                        check_version,
                        opts,
                    )?;
                }
                ObjState::AfterValue => match peek(bytes, pos) {
                    Some(b',') => {
                        pos = pos.saturating_add(1);
                        *state = ObjState::ExpectKey;
                    }
                    Some(b'}') => {
                        pos = pos.saturating_add(1);
                        let closed = pop_object(&mut stack, opts.build_dom);
                        attach_value(&mut stack, &mut root_value, closed, opts.build_dom);
                    }
                    _ => return Err("expected `,` or `}` in JSON object".to_owned()),
                },
            },
            Frame::Array { state, .. } => match *state {
                ArrState::StartOrEnd => {
                    if peek(bytes, pos) == Some(b']') {
                        pos = pos.saturating_add(1);
                        let closed = pop_array(&mut stack, opts.build_dom);
                        attach_value(&mut stack, &mut root_value, closed, opts.build_dom);
                    } else {
                        *state = ArrState::AfterValue;
                        consume_value(
                            bytes,
                            &mut pos,
                            &mut stack,
                            &mut root_value,
                            false,
                            false,
                            opts,
                        )?;
                    }
                }
                ArrState::ExpectValue => {
                    *state = ArrState::AfterValue;
                    consume_value(
                        bytes,
                        &mut pos,
                        &mut stack,
                        &mut root_value,
                        false,
                        false,
                        opts,
                    )?;
                }
                ArrState::AfterValue => match peek(bytes, pos) {
                    Some(b',') => {
                        pos = pos.saturating_add(1);
                        *state = ArrState::ExpectValue;
                    }
                    Some(b']') => {
                        pos = pos.saturating_add(1);
                        let closed = pop_array(&mut stack, opts.build_dom);
                        attach_value(&mut stack, &mut root_value, closed, opts.build_dom);
                    }
                    _ => return Err("expected `,` or `]` in JSON array".to_owned()),
                },
            },
        }
    }

    skip_ws(bytes, &mut pos);
    if pos != bytes.len() {
        return Err("unexpected trailing content after JSON value".to_owned());
    }
    Ok(root_value.unwrap_or(JsonValue::Null))
}

fn insert_object_key(
    keys: &mut HashMap<String, u32>,
    entries: &mut Vec<(String, JsonValue)>,
    pending_slot: &mut Option<usize>,
    key: String,
    check_root_version: bool,
    pending_version: &mut bool,
    opts: ParseOptions,
) -> Result<(), String> {
    if let Some(&existing_slot) = keys.get(&key) {
        if !opts.allow_duplicate_keys {
            return Err(format!("duplicate JSON object key `{key}`"));
        }
        *pending_version = check_root_version && key == "version";
        if opts.build_dom {
            *pending_slot = usize::try_from(existing_slot).ok();
        }
        return Ok(());
    }
    *pending_version = check_root_version && key == "version";
    if opts.build_dom {
        let idx = entries.len();
        let slot = u32::try_from(idx).map_err(|_| "JSON object exceeds entry limit".to_owned())?;
        keys.insert(key.clone(), slot);
        entries.push((key, JsonValue::Null));
        *pending_slot = Some(idx);
    } else {
        keys.insert(key, 0);
    }
    Ok(())
}

fn pop_object(stack: &mut Vec<Frame>, build_dom: bool) -> JsonValue {
    match stack.pop() {
        Some(Frame::Object { keys, entries, .. }) if build_dom => {
            JsonValue::Object(JsonObject {
                index: keys,
                entries,
            })
        }
        _ => JsonValue::Null,
    }
}

fn pop_array(stack: &mut Vec<Frame>, build_dom: bool) -> JsonValue {
    match stack.pop() {
        Some(Frame::Array { items, .. }) if build_dom => JsonValue::Array(items),
        _ => JsonValue::Null,
    }
}

fn attach_value(
    stack: &mut [Frame],
    root_value: &mut Option<JsonValue>,
    value: JsonValue,
    build_dom: bool,
) {
    if let Some(parent) = stack.last_mut() {
        match parent {
            Frame::Object {
                entries,
                pending_slot,
                state,
                ..
            } => {
                if build_dom
                    && let Some(idx) = pending_slot.take()
                    && let Some((_, slot_val)) = entries.get_mut(idx)
                {
                    *slot_val = value;
                }
                *state = ObjState::AfterValue;
            }
            Frame::Array { items, state } => {
                if build_dom {
                    items.push(value);
                }
                *state = ArrState::AfterValue;
            }
        }
    } else if build_dom {
        *root_value = Some(value);
    }
}

fn consume_value(
    bytes: &[u8],
    pos: &mut usize,
    stack: &mut Vec<Frame>,
    root_value: &mut Option<JsonValue>,
    is_root: bool,
    check_version: bool,
    opts: ParseOptions,
) -> Result<(), String> {
    skip_ws(bytes, pos);
    let Some(byte) = peek(bytes, *pos) else {
        return Err("unexpected end of JSON input".to_owned());
    };
    if check_version {
        let ver = parse_strict_version_integer(bytes, pos)?;
        attach_value(stack, root_value, JsonValue::U64(ver), opts.build_dom);
        return Ok(());
    }
    match byte {
        b'{' => {
            if stack.len() >= opts.max_depth {
                return Err(format!(
                    "JSON nesting depth exceeds limit ({})",
                    opts.max_depth
                ));
            }
            *pos = pos.saturating_add(1);
            stack.push(Frame::Object {
                keys: HashMap::new(),
                entries: Vec::new(),
                pending_slot: None,
                state: ObjState::StartOrEnd,
                is_root,
                pending_version: false,
            });
            Ok(())
        }
        b'[' => {
            if stack.len() >= opts.max_depth {
                return Err(format!(
                    "JSON nesting depth exceeds limit ({})",
                    opts.max_depth
                ));
            }
            *pos = pos.saturating_add(1);
            stack.push(Frame::Array {
                items: Vec::new(),
                state: ArrState::StartOrEnd,
            });
            Ok(())
        }
        b'"' => {
            let text = parse_json_string(bytes, pos)?;
            let val = if opts.build_dom {
                JsonValue::String(text)
            } else {
                JsonValue::Null
            };
            attach_value(stack, root_value, val, opts.build_dom);
            Ok(())
        }
        b't' => {
            parse_literal(bytes, pos, b"true")?;
            attach_value(stack, root_value, JsonValue::Bool(true), opts.build_dom);
            Ok(())
        }
        b'f' => {
            parse_literal(bytes, pos, b"false")?;
            attach_value(stack, root_value, JsonValue::Bool(false), opts.build_dom);
            Ok(())
        }
        b'n' => {
            parse_literal(bytes, pos, b"null")?;
            attach_value(stack, root_value, JsonValue::Null, opts.build_dom);
            Ok(())
        }
        b'-' | b'0'..=b'9' => {
            let num = parse_json_number(bytes, pos)?;
            attach_value(stack, root_value, num, opts.build_dom);
            Ok(())
        }
        _ => Err(format!("unexpected JSON token byte 0x{byte:02x}")),
    }
}

fn parse_strict_version_integer(bytes: &[u8], pos: &mut usize) -> Result<u64, String> {
    let start = *pos;
    let _ = parse_json_number(bytes, pos)?;
    let raw = bytes
        .get(start..*pos)
        .ok_or_else(|| "invalid version token slice".to_owned())?;
    let Some(&first) = raw.first() else {
        return Err("`version` must be a positive integer".to_owned());
    };
    if !matches!(first, b'1'..=b'9') || !raw.iter().all(u8::is_ascii_digit) {
        return Err(
            "`version` must match raw positive integer grammar ^[1-9][0-9]*$".to_owned(),
        );
    }
    let text = std::str::from_utf8(raw).map_err(|_| "invalid UTF-8 in `version`".to_owned())?;
    let value = text
        .parse::<u64>()
        .map_err(|_| "`version` exceeds 64-bit unsigned integer range".to_owned())?;
    if value == 0 || value > MAX_SAFE_JSON_INTEGER {
        return Err(format!(
            "`version` must be in 1..={MAX_SAFE_JSON_INTEGER}, found {value}"
        ));
    }
    Ok(value)
}

fn parse_literal(bytes: &[u8], pos: &mut usize, expected: &[u8]) -> Result<(), String> {
    let end = pos.saturating_add(expected.len());
    if bytes.get(*pos..end) != Some(expected) {
        return Err("malformed JSON literal".to_owned());
    }
    *pos = end;
    Ok(())
}

fn parse_json_number(bytes: &[u8], pos: &mut usize) -> Result<JsonValue, String> {
    let start = *pos;
    let is_neg = peek(bytes, *pos) == Some(b'-');
    if is_neg {
        *pos = pos.saturating_add(1);
    }
    match peek(bytes, *pos) {
        Some(b'0') => {
            *pos = pos.saturating_add(1);
        }
        Some(b'1'..=b'9') => {
            *pos = pos.saturating_add(1);
            while matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
                *pos = pos.saturating_add(1);
            }
        }
        _ => return Err("invalid JSON number".to_owned()),
    }
    let mut is_float = false;
    if peek(bytes, *pos) == Some(b'.') {
        is_float = true;
        *pos = pos.saturating_add(1);
        if !matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
            return Err("expected digit after decimal point in JSON number".to_owned());
        }
        while matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
            *pos = pos.saturating_add(1);
        }
    }
    if matches!(peek(bytes, *pos), Some(b'e' | b'E')) {
        is_float = true;
        *pos = pos.saturating_add(1);
        if matches!(peek(bytes, *pos), Some(b'+' | b'-')) {
            *pos = pos.saturating_add(1);
        }
        if !matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
            return Err("expected digit in JSON number exponent".to_owned());
        }
        while matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
            *pos = pos.saturating_add(1);
        }
    }
    let raw = bytes
        .get(start..*pos)
        .ok_or_else(|| "invalid JSON number slice".to_owned())?;
    let text = std::str::from_utf8(raw).map_err(|_| "invalid UTF-8 in JSON number".to_owned())?;
    if !is_neg && !is_float && let Ok(n) = text.parse::<u64>() {
        return Ok(JsonValue::U64(n));
    }
    if !is_float && text != "-0" && let Ok(n) = text.parse::<i64>() {
        return Ok(JsonValue::I64(n));
    }
    if text.parse::<f64>().is_ok_and(f64::is_finite) {
        return Ok(JsonValue::NumberOther(text.to_owned()));
    }
    Err("JSON number out of range".to_owned())
}

fn parse_json_string(bytes: &[u8], pos: &mut usize) -> Result<String, String> {
    if peek(bytes, *pos) != Some(b'"') {
        return Err("expected `\"` to begin JSON string".to_owned());
    }
    *pos = pos.saturating_add(1);
    let mut out = String::new();
    let mut chunk_start = *pos;
    while let Some(byte) = peek(bytes, *pos) {
        match byte {
            b'"' => {
                append_utf8_slice(bytes, chunk_start, *pos, &mut out)?;
                *pos = pos.saturating_add(1);
                return Ok(out);
            }
            b'\\' => {
                append_utf8_slice(bytes, chunk_start, *pos, &mut out)?;
                *pos = pos.saturating_add(1);
                let Some(esc) = peek(bytes, *pos) else {
                    return Err("unterminated escape sequence in JSON string".to_owned());
                };
                *pos = pos.saturating_add(1);
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code_unit = parse_hex4(bytes, pos)?;
                        if (0xD800..=0xDBFF).contains(&code_unit) {
                            if bytes.get(*pos..pos.saturating_add(2)) != Some(b"\\u") {
                                return Err("unpaired high UTF-16 surrogate in JSON string".to_owned());
                            }
                            *pos = pos.saturating_add(2);
                            let low = parse_hex4(bytes, pos)?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("invalid low UTF-16 surrogate in JSON string".to_owned());
                            }
                            let hi_bits = u32::from(code_unit.saturating_sub(0xD800));
                            let lo_bits = u32::from(low.saturating_sub(0xDC00));
                            let scalar = 0x1_0000u32
                                .saturating_add(hi_bits << 10)
                                .saturating_add(lo_bits);
                            let ch = char::from_u32(scalar)
                                .ok_or_else(|| "invalid Unicode scalar in JSON string".to_owned())?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code_unit) {
                            return Err("unpaired low UTF-16 surrogate in JSON string".to_owned());
                        } else {
                            let ch = char::from_u32(u32::from(code_unit))
                                .ok_or_else(|| "invalid Unicode escape in JSON string".to_owned())?;
                            out.push(ch);
                        }
                    }
                    _ => return Err("invalid escape sequence in JSON string".to_owned()),
                }
                chunk_start = *pos;
            }
            0x00..=0x1F => {
                return Err("unescaped control character in JSON string".to_owned());
            }
            _ => {
                *pos = pos.saturating_add(1);
            }
        }
    }
    Err("unterminated JSON string".to_owned())
}

/// Escapes `text` as a double-quoted RFC 8259 JSON string literal, matching
/// `serde_json::to_string(&str)` byte-for-byte.
pub fn json_escape_string(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let code = c as u32;
                let hi = ((code >> 4) & 0xF) as usize;
                let lo = (code & 0xF) as usize;
                out.push_str("\\u00");
                if let (Some(&h), Some(&l)) = (HEX.get(hi), HEX.get(lo)) {
                    out.push(h as char);
                    out.push(l as char);
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn append_utf8_slice(bytes: &[u8], start: usize, end: usize, out: &mut String) -> Result<(), String> {
    if start < end {
        let slice = bytes
            .get(start..end)
            .ok_or_else(|| "invalid JSON string bounds".to_owned())?;
        let text = std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 in JSON string".to_owned())?;
        out.push_str(text);
    }
    Ok(())
}

fn parse_hex4(bytes: &[u8], pos: &mut usize) -> Result<u16, String> {
    let end = pos.saturating_add(4);
    let Some(slice) = bytes.get(*pos..end) else {
        return Err("truncated \\uXXXX escape in JSON string".to_owned());
    };
    let mut val: u16 = 0;
    for &byte in slice {
        let nibble: u16 = match byte {
            b'0'..=b'9' => u16::from(byte.saturating_sub(b'0')),
            b'a'..=b'f' => u16::from(byte.saturating_sub(b'a')).saturating_add(10),
            b'A'..=b'F' => u16::from(byte.saturating_sub(b'A')).saturating_add(10),
            _ => return Err("invalid hex digit in \\uXXXX escape".to_owned()),
        };
        val = (val << 4) | nibble;
    }
    *pos = end;
    Ok(val)
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while matches!(peek(bytes, *pos), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        *pos = pos.saturating_add(1);
    }
}

fn peek(bytes: &[u8], pos: usize) -> Option<u8> {
    bytes.get(pos).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_strict_json_integer_and_bool_accessors_match_serde_json() {
        let cases: &[(&str, Option<u64>, Option<i64>, Option<bool>)] = &[
            ("0", Some(0), Some(0), None),
            ("-0", None, None, None),
            ("-1", None, Some(-1), None),
            ("-9223372036854775808", None, Some(i64::MIN), None),
            ("9223372036854775807", Some(i64::MAX as u64), Some(i64::MAX), None),
            ("9223372036854775808", Some(9_223_372_036_854_775_808), None, None),
            ("18446744073709551615", Some(u64::MAX), None, None),
            ("1.0", None, None, None),
            ("1e2", None, None, None),
            ("true", None, None, Some(true)),
            ("false", None, None, Some(false)),
            ("null", None, None, None),
        ];
        for &(input, expect_u64, expect_i64, expect_bool) in cases {
            let parsed = parse_strict_json(input.as_bytes(), false);
            assert!(parsed.is_ok(), "failed to parse {input}: {parsed:?}");
            if let Ok(val) = parsed {
                assert_eq!(val.as_u64(), expect_u64, "as_u64 mismatch for {input}");
                assert_eq!(val.as_i64(), expect_i64, "as_i64 mismatch for {input}");
                assert_eq!(val.as_bool(), expect_bool, "as_bool mismatch for {input}");
            }
        }
    }
}
