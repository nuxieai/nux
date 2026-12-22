//! Strict iterative RFC 8259 JSON validator rejecting duplicate object
//! member names, UTF-8 BOMs, embedded NUL bytes, excessive nesting depth,
//! and non-canonical `version` number tokens (`^[1-9][0-9]*$` in
//! `1..=2^53 - 1`) before downstream `serde_json` deserialization.

use std::collections::HashMap;

/// Maximum JSON container nesting depth accepted by `nux-bundle-verify`.
pub const MAX_JSON_DEPTH: usize = 64;

/// Maximum IEEE-754 safe integer (`2^53 - 1`), matching cross-SDK JS/TS limits.
pub const MAX_SAFE_JSON_INTEGER: u64 = 9_007_199_254_740_991;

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
        state: ObjState,
        is_root: bool,
        pending_key: Option<String>,
    },
    Array {
        state: ArrState,
    },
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
    let mut expect_root_value = true;

    loop {
        if expect_root_value {
            expect_root_value = false;
            consume_value(bytes, &mut pos, &mut stack, true, false)?;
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
            Frame::Object { keys, state, is_root, pending_key } => match *state {
                ObjState::StartOrEnd => {
                    if peek(bytes, pos) == Some(b'}') {
                        pos = pos.saturating_add(1);
                        stack.pop();
                        complete_value_in_parent(&mut stack);
                    } else {
                        let key = parse_json_string(bytes, &mut pos)?;
                        if keys.insert(key.clone(), 0).is_some() {
                            return Err(format!("duplicate JSON object key `{key}`"));
                        }
                        *pending_key = Some(key);
                        *state = ObjState::ExpectColon;
                    }
                }
                ObjState::ExpectKey => {
                    let key = parse_json_string(bytes, &mut pos)?;
                    if keys.insert(key.clone(), 0).is_some() {
                        return Err(format!("duplicate JSON object key `{key}`"));
                    }
                    *pending_key = Some(key);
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
                    let check_version = check_top_level_version
                        && *is_root
                        && pending_key.as_deref() == Some("version");
                    *pending_key = None;
                    *state = ObjState::AfterValue;
                    consume_value(bytes, &mut pos, &mut stack, false, check_version)?;
                }
                ObjState::AfterValue => match peek(bytes, pos) {
                    Some(b',') => {
                        pos = pos.saturating_add(1);
                        *state = ObjState::ExpectKey;
                    }
                    Some(b'}') => {
                        pos = pos.saturating_add(1);
                        stack.pop();
                        complete_value_in_parent(&mut stack);
                    }
                    _ => return Err("expected `,` or `}` in JSON object".to_owned()),
                },
            },
            Frame::Array { state } => match *state {
                ArrState::StartOrEnd => {
                    if peek(bytes, pos) == Some(b']') {
                        pos = pos.saturating_add(1);
                        stack.pop();
                        complete_value_in_parent(&mut stack);
                    } else {
                        *state = ArrState::AfterValue;
                        consume_value(bytes, &mut pos, &mut stack, false, false)?;
                    }
                }
                ArrState::ExpectValue => {
                    *state = ArrState::AfterValue;
                    consume_value(bytes, &mut pos, &mut stack, false, false)?;
                }
                ArrState::AfterValue => match peek(bytes, pos) {
                    Some(b',') => {
                        pos = pos.saturating_add(1);
                        *state = ArrState::ExpectValue;
                    }
                    Some(b']') => {
                        pos = pos.saturating_add(1);
                        stack.pop();
                        complete_value_in_parent(&mut stack);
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
    Ok(())
}

fn complete_value_in_parent(stack: &mut [Frame]) {
    if let Some(parent) = stack.last_mut() {
        match parent {
            Frame::Object { state, .. } => *state = ObjState::AfterValue,
            Frame::Array { state } => *state = ArrState::AfterValue,
        }
    }
}

fn consume_value(
    bytes: &[u8],
    pos: &mut usize,
    stack: &mut Vec<Frame>,
    is_root: bool,
    check_version: bool,
) -> Result<(), String> {
    skip_ws(bytes, pos);
    let Some(byte) = peek(bytes, *pos) else {
        return Err("unexpected end of JSON input".to_owned());
    };
    if check_version {
        return parse_strict_version_integer(bytes, pos);
    }
    match byte {
        b'{' => {
            if stack.len() >= MAX_JSON_DEPTH {
                return Err(format!("JSON nesting depth exceeds limit ({MAX_JSON_DEPTH})"));
            }
            *pos = pos.saturating_add(1);
            stack.push(Frame::Object {
                keys: HashMap::new(),
                state: ObjState::StartOrEnd,
                is_root,
                pending_key: None,
            });
            Ok(())
        }
        b'[' => {
            if stack.len() >= MAX_JSON_DEPTH {
                return Err(format!("JSON nesting depth exceeds limit ({MAX_JSON_DEPTH})"));
            }
            *pos = pos.saturating_add(1);
            stack.push(Frame::Array { state: ArrState::StartOrEnd });
            Ok(())
        }
        b'"' => {
            let _ = parse_json_string(bytes, pos)?;
            Ok(())
        }
        b't' => parse_literal(bytes, pos, b"true"),
        b'f' => parse_literal(bytes, pos, b"false"),
        b'n' => parse_literal(bytes, pos, b"null"),
        b'-' | b'0'..=b'9' => parse_json_number(bytes, pos),
        _ => Err(format!("unexpected JSON token byte 0x{byte:02x}")),
    }
}

fn parse_strict_version_integer(bytes: &[u8], pos: &mut usize) -> Result<(), String> {
    let start = *pos;
    parse_json_number(bytes, pos)?;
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
    Ok(())
}

fn parse_literal(bytes: &[u8], pos: &mut usize, expected: &[u8]) -> Result<(), String> {
    let end = pos.saturating_add(expected.len());
    if bytes.get(*pos..end) != Some(expected) {
        return Err("malformed JSON literal".to_owned());
    }
    *pos = end;
    Ok(())
}

fn parse_json_number(bytes: &[u8], pos: &mut usize) -> Result<(), String> {
    if peek(bytes, *pos) == Some(b'-') {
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
    if peek(bytes, *pos) == Some(b'.') {
        *pos = pos.saturating_add(1);
        if !matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
            return Err("expected digit after decimal point in JSON number".to_owned());
        }
        while matches!(peek(bytes, *pos), Some(b'0'..=b'9')) {
            *pos = pos.saturating_add(1);
        }
    }
    if matches!(peek(bytes, *pos), Some(b'e' | b'E')) {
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
    Ok(())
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
