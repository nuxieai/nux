//! Zero-dependency, memory-budgeted RFC 8259 JSON reader for glTF 2.0
//! descriptions.
//!
//! Avoids pulling `serde` / `serde_json` generic deserializers into WASM while
//! preserving RFC 8259 syntax validation, recursion-depth bounds, exact
//! `Syntax` vs `Data` vs `TooLarge` error classification, and incremental
//! [`Budget`] accounting for lists and maps.

use std::borrow::Cow;

use super::budget::{Budget, List, Map, PER_VALUE};
use super::error::{ReadError, ReadResult};

/// Maximum container nesting depth, matching `serde_json`'s default recursion
/// limit.
const MAX_DEPTH: usize = 128;

/// Classification of JSON parse failures, matching `nux_model3d`'s public
/// [`ReadError`] mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JsonError {
    /// Invalid UTF-8, RFC 8259 syntax error, unexpected EOF, trailing content,
    /// or nesting depth past [`MAX_DEPTH`].
    Syntax,
    /// Valid JSON syntax that does not match the expected glTF 2.0 schema
    /// (wrong type, missing required field, duplicate struct field,
    /// out-of-range integer/float, or wrong fixed array length).
    Data,
    /// [`Budget`] exhausted or allocation failed.
    TooLarge,
}

impl JsonError {
    #[cold]
    #[inline(never)]
    pub(super) fn into_read_error(self) -> Box<ReadError> {
        match self {
            Self::Syntax => ReadError::damaged_box("its description is not valid JSON"),
            Self::Data => ReadError::damaged_box("its description does not follow glTF 2.0"),
            Self::TooLarge => ReadError::too_large(),
        }
    }
}

/// Parses UTF-8 JSON bytes with `parse_fn`, rejecting trailing tokens.
pub(super) fn parse_bytes<'a, T>(
    bytes: &'a [u8],
    budget: Option<&'a Budget>,
    parse_fn: fn(&mut JsonReader<'a>) -> Result<T, JsonError>,
) -> ReadResult<T> {
    let text = std::str::from_utf8(bytes).map_err(|_| JsonError::Syntax.into_read_error())?;
    parse_str(text, budget, parse_fn).map_err(JsonError::into_read_error)
}

/// Parses a JSON string slice with `parse_fn`, rejecting trailing tokens.
pub(super) fn parse_str<'a, T>(
    text: &'a str,
    budget: Option<&'a Budget>,
    parse_fn: fn(&mut JsonReader<'a>) -> Result<T, JsonError>,
) -> Result<T, JsonError> {
    let mut reader = JsonReader::new(text, budget);
    let value = parse_fn(&mut reader)?;
    reader.finish()?;
    Ok(value)
}

/// Marks field `bit` as seen in a struct object, rejecting duplicate keys with
/// [`JsonError::Data`].
#[inline]
pub(super) fn claim_field(seen: &mut u32, bit: u32) -> Result<(), JsonError> {
    let mask = 1u32 << bit;
    if (*seen & mask) != 0 {
        return Err(JsonError::Data);
    }
    *seen |= mask;
    Ok(())
}

pub(super) struct JsonReader<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
    budget: Option<&'a Budget>,
}

struct NumberSpan<'a> {
    slice: &'a str,
    is_neg: bool,
    is_float: bool,
}

impl<'a> JsonReader<'a> {
    pub(super) fn new(input: &'a str, budget: Option<&'a Budget>) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
            depth: 0,
            budget,
        }
    }

    pub(super) fn finish(&mut self) -> Result<(), JsonError> {
        self.skip_ws();
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(JsonError::Syntax)
        }
    }

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline]
    pub(super) fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn enter_depth(&mut self) -> Result<(), JsonError> {
        if self.depth >= MAX_DEPTH {
            return Err(JsonError::Syntax);
        }
        self.depth += 1;
        Ok(())
    }

    fn charge_budget(&self, bytes: Option<usize>) -> Result<(), JsonError> {
        if let Some(budget) = self.budget {
            budget.charge(bytes).map_err(|_| JsonError::TooLarge)?;
        }
        Ok(())
    }

    /// Distinguishes a valid JSON value of the wrong type (`Data`) from
    /// malformed JSON or EOF (`Syntax`).
    #[cold]
    #[inline(never)]
    fn wrong_type(&mut self) -> JsonError {
        match self.skip_value() {
            Ok(()) => JsonError::Data,
            Err(err) => err,
        }
    }

    fn consume_literal(&mut self, expected: &[u8]) -> Result<(), JsonError> {
        let end = self.pos.checked_add(expected.len()).ok_or(JsonError::Syntax)?;
        if self.bytes.get(self.pos..end) != Some(expected) {
            return Err(JsonError::Syntax);
        }
        self.pos = end;
        Ok(())
    }

    #[inline(never)]
    fn try_consume_null(&mut self) -> Result<bool, JsonError> {
        self.skip_ws();
        if self.peek() == Some(b'n') {
            self.consume_literal(b"null")?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Reads `null` as `Ok(None)`, or delegates any other value to `read_val`.
    pub(super) fn read_opt<T>(
        &mut self,
        read_val: fn(&mut Self) -> Result<T, JsonError>,
    ) -> Result<Option<T>, JsonError> {
        if self.try_consume_null()? {
            return Ok(None);
        }
        read_val(self).map(Some)
    }

    #[inline(never)]
    pub(super) fn read_bool(&mut self) -> Result<bool, JsonError> {
        self.skip_ws();
        match self.peek() {
            Some(b't') => {
                self.consume_literal(b"true")?;
                Ok(true)
            }
            Some(b'f') => {
                self.consume_literal(b"false")?;
                Ok(false)
            }
            _ => Err(self.wrong_type()),
        }
    }

    #[inline(never)]
    fn scan_number(&mut self) -> Result<NumberSpan<'a>, JsonError> {
        self.skip_ws();
        if !matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
            return Err(self.wrong_type());
        }
        let start = self.pos;
        let is_neg = self.peek() == Some(b'-');
        if is_neg {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(JsonError::Syntax);
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(JsonError::Syntax),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::Syntax);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::Syntax);
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let slice = self.input.get(start..self.pos).ok_or(JsonError::Syntax)?;
        Ok(NumberSpan {
            slice,
            is_neg,
            is_float,
        })
    }

    #[inline(never)]
    pub(super) fn read_u64(&mut self) -> Result<u64, JsonError> {
        let span = self.scan_number()?;
        if span.is_neg || span.is_float {
            return Err(JsonError::Data);
        }
        span.slice.parse::<u64>().map_err(|_| JsonError::Data)
    }

    #[inline(never)]
    pub(super) fn read_u32(&mut self) -> Result<u32, JsonError> {
        u32::try_from(self.read_u64()?).map_err(|_| JsonError::Data)
    }

    #[inline(never)]
    pub(super) fn read_usize(&mut self) -> Result<usize, JsonError> {
        usize::try_from(self.read_u64()?).map_err(|_| JsonError::Data)
    }

    #[inline(never)]
    pub(super) fn read_f32(&mut self) -> Result<f32, JsonError> {
        let span = self.scan_number()?;
        let value = span.slice.parse::<f64>().map_err(|_| JsonError::Data)?;
        if !value.is_finite() {
            return Err(JsonError::Data);
        }
        Ok(value as f32)
    }

    #[inline(never)]
    fn read_f32_slice(&mut self, out: &mut [f32]) -> Result<(), JsonError> {
        self.skip_ws();
        if self.peek() != Some(b'[') {
            return Err(self.wrong_type());
        }
        self.enter_depth()?;
        self.pos += 1;
        let result = (|| {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return if out.is_empty() {
                    Ok(())
                } else {
                    Err(JsonError::Data)
                };
            }
            let mut count = 0usize;
            let mut too_many = false;
            loop {
                if let Some(slot) = out.get_mut(count) {
                    *slot = self.read_f32()?;
                    count += 1;
                } else {
                    too_many = true;
                    self.skip_value()?;
                }
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b']') => {
                        self.pos += 1;
                        return if !too_many && count == out.len() {
                            Ok(())
                        } else {
                            Err(JsonError::Data)
                        };
                    }
                    _ => return Err(JsonError::Syntax),
                }
            }
        })();
        self.depth -= 1;
        result
    }

    pub(super) fn read_f32_array<const N: usize>(&mut self) -> Result<[f32; N], JsonError> {
        let mut arr = [0.0f32; N];
        self.read_f32_slice(&mut arr)?;
        Ok(arr)
    }

    fn parse_hex4(&mut self) -> Result<u16, JsonError> {
        let end = self.pos.checked_add(4).ok_or(JsonError::Syntax)?;
        let slice = self.bytes.get(self.pos..end).ok_or(JsonError::Syntax)?;
        let mut value = 0u16;
        for &b in slice {
            let nibble = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a') + 10,
                b'A'..=b'F' => u16::from(b - b'A') + 10,
                _ => return Err(JsonError::Syntax),
            };
            value = (value << 4) | nibble;
        }
        self.pos = end;
        Ok(value)
    }

    fn read_unicode_escape(&mut self) -> Result<char, JsonError> {
        let code_unit = self.parse_hex4()?;
        if (0xD800..=0xDBFF).contains(&code_unit) {
            let end = self.pos.checked_add(2).ok_or(JsonError::Syntax)?;
            if self.bytes.get(self.pos..end) != Some(b"\\u") {
                return Err(JsonError::Syntax);
            }
            self.pos = end;
            let low = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(JsonError::Syntax);
            }
            let hi = u32::from(code_unit - 0xD800);
            let lo = u32::from(low - 0xDC00);
            char::from_u32(0x1_0000 + (hi << 10) + lo).ok_or(JsonError::Syntax)
        } else if (0xDC00..=0xDFFF).contains(&code_unit) {
            Err(JsonError::Syntax)
        } else {
            char::from_u32(u32::from(code_unit)).ok_or(JsonError::Syntax)
        }
    }

    /// Reads a JSON string, borrowing directly from `input` when unescaped.
    #[inline(never)]
    pub(super) fn read_string_cow(&mut self) -> Result<Cow<'a, str>, JsonError> {
        self.skip_ws();
        if self.peek() != Some(b'"') {
            return Err(self.wrong_type());
        }
        self.pos += 1;
        let start = self.pos;
        let mut owned: Option<String> = None;
        let mut chunk_start = start;
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    let end = self.pos;
                    self.pos += 1;
                    if let Some(mut out) = owned {
                        if chunk_start < end {
                            let tail = self
                                .input
                                .get(chunk_start..end)
                                .ok_or(JsonError::Syntax)?;
                            out.push_str(tail);
                        }
                        return Ok(Cow::Owned(out));
                    }
                    let slice = self.input.get(start..end).ok_or(JsonError::Syntax)?;
                    return Ok(Cow::Borrowed(slice));
                }
                b'\\' => {
                    let out = owned.get_or_insert_with(String::new);
                    if chunk_start < self.pos {
                        let chunk = self
                            .input
                            .get(chunk_start..self.pos)
                            .ok_or(JsonError::Syntax)?;
                        out.push_str(chunk);
                    }
                    self.pos += 1;
                    let esc = self.peek().ok_or(JsonError::Syntax)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => out.push(self.read_unicode_escape()?),
                        _ => return Err(JsonError::Syntax),
                    }
                    chunk_start = self.pos;
                }
                0x00..=0x1F => return Err(JsonError::Syntax),
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(JsonError::Syntax)
    }

    #[inline(never)]
    pub(super) fn read_string(&mut self) -> Result<String, JsonError> {
        self.read_string_cow().map(Cow::into_owned)
    }

    /// Validates a JSON string without allocating.
    #[inline(never)]
    fn skip_string(&mut self) -> Result<(), JsonError> {
        if self.peek() != Some(b'"') {
            return Err(JsonError::Syntax);
        }
        self.pos += 1;
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(());
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self.peek().ok_or(JsonError::Syntax)?;
                    self.pos += 1;
                    match esc {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        b'u' => {
                            let _ = self.read_unicode_escape()?;
                        }
                        _ => return Err(JsonError::Syntax),
                    }
                }
                0x00..=0x1F => return Err(JsonError::Syntax),
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(JsonError::Syntax)
    }

    /// Skips and syntax-validates any JSON value without allocating.
    #[inline(never)]
    pub(super) fn skip_value(&mut self) -> Result<(), JsonError> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => {
                self.enter_depth()?;
                self.pos += 1;
                let result = (|| {
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        return Ok(());
                    }
                    loop {
                        self.skip_ws();
                        self.skip_string()?;
                        self.skip_ws();
                        if self.peek() != Some(b':') {
                            return Err(JsonError::Syntax);
                        }
                        self.pos += 1;
                        self.skip_value()?;
                        self.skip_ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                            }
                            Some(b'}') => {
                                self.pos += 1;
                                return Ok(());
                            }
                            _ => return Err(JsonError::Syntax),
                        }
                    }
                })();
                self.depth -= 1;
                result
            }
            Some(b'[') => {
                self.enter_depth()?;
                self.pos += 1;
                let result = (|| {
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        return Ok(());
                    }
                    loop {
                        self.skip_value()?;
                        self.skip_ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                            }
                            Some(b']') => {
                                self.pos += 1;
                                return Ok(());
                            }
                            _ => return Err(JsonError::Syntax),
                        }
                    }
                })();
                self.depth -= 1;
                result
            }
            Some(b'"') => self.skip_string(),
            Some(b't') => self.consume_literal(b"true"),
            Some(b'f') => self.consume_literal(b"false"),
            Some(b'n') => self.consume_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => {
                let _ = self.scan_number()?;
                Ok(())
            }
            _ => Err(JsonError::Syntax),
        }
    }

    /// Captures any valid JSON value as its exact raw JSON slice.
    #[inline(never)]
    pub(super) fn read_raw_boxed(&mut self) -> Result<Box<str>, JsonError> {
        self.skip_ws();
        let start = self.pos;
        self.skip_value()?;
        let raw = self.input.get(start..self.pos).ok_or(JsonError::Syntax)?;
        Ok(Box::from(raw))
    }

    /// Reads a JSON object, invoking `on_field` for each `(key, value)` entry.
    #[inline(never)]
    pub(super) fn read_object(
        &mut self,
        on_field: &mut dyn FnMut(&mut Self, &str) -> Result<(), JsonError>,
    ) -> Result<(), JsonError> {
        self.skip_ws();
        if self.peek() != Some(b'{') {
            return Err(self.wrong_type());
        }
        self.enter_depth()?;
        self.pos += 1;
        let result = (|| {
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                if self.peek() != Some(b'"') {
                    return Err(JsonError::Syntax);
                }
                let key = self.read_string_cow()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return Err(JsonError::Syntax);
                }
                self.pos += 1;
                on_field(self, &key)?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    _ => return Err(JsonError::Syntax),
                }
            }
        })();
        self.depth -= 1;
        result
    }

    /// Reads a JSON array, invoking `on_item` for each element.
    #[inline(never)]
    pub(super) fn read_array(
        &mut self,
        on_item: &mut dyn FnMut(&mut Self) -> Result<(), JsonError>,
    ) -> Result<(), JsonError> {
        self.skip_ws();
        if self.peek() != Some(b'[') {
            return Err(self.wrong_type());
        }
        self.enter_depth()?;
        self.pos += 1;
        let result = (|| {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                on_item(self)?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    _ => return Err(JsonError::Syntax),
                }
            }
        })();
        self.depth -= 1;
        result
    }

    #[inline(never)]
    fn enter_array(&mut self) -> Result<bool, JsonError> {
        self.skip_ws();
        if self.peek() != Some(b'[') {
            return Err(self.wrong_type());
        }
        self.enter_depth()?;
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(false);
        }
        Ok(true)
    }

    #[inline(never)]
    fn next_array_item(&mut self) -> Result<bool, JsonError> {
        self.skip_ws();
        match self.peek() {
            Some(b',') => {
                self.pos += 1;
                Ok(true)
            }
            Some(b']') => {
                self.pos += 1;
                self.depth -= 1;
                Ok(false)
            }
            _ => {
                self.depth -= 1;
                Err(JsonError::Syntax)
            }
        }
    }

    #[inline(never)]
    fn charge_list_growth(&self, cap: usize, elem_size: usize) -> Result<usize, JsonError> {
        let more = cap.max(4);
        self.charge_budget(more.checked_mul(elem_size.saturating_add(PER_VALUE)))?;
        Ok(more)
    }

    /// Reads a memory-budgeted JSON array into [`List<T>`].
    pub(super) fn read_list<T>(
        &mut self,
        read_elem: fn(&mut Self) -> Result<T, JsonError>,
    ) -> Result<List<T>, JsonError> {
        let mut values = Vec::new();
        if !self.enter_array()? {
            return Ok(List::from_vec(values));
        }
        loop {
            let elem = match read_elem(self) {
                Ok(elem) => elem,
                Err(err) => {
                    self.depth -= 1;
                    return Err(err);
                }
            };
            if values.len() == values.capacity() {
                let more = match self.charge_list_growth(values.capacity(), size_of::<T>()) {
                    Ok(more) => more,
                    Err(err) => {
                        self.depth -= 1;
                        return Err(err);
                    }
                };
                if values.try_reserve_exact(more).is_err() {
                    self.depth -= 1;
                    return Err(JsonError::TooLarge);
                }
            }
            values.push(elem);
            if !self.next_array_item()? {
                break;
            }
        }
        Ok(List::from_vec(values))
    }

    /// Reads a memory-budgeted JSON object into [`Map<V>`].
    pub(super) fn read_map<V>(
        &mut self,
        read_val: fn(&mut Self) -> Result<V, JsonError>,
    ) -> Result<Map<V>, JsonError> {
        let mut map = Map::default();
        self.read_object(&mut |r, key| {
            let value = read_val(r)?;
            // Charge both the BTreeMap<String, u32> index (nodes at least half
            // full) and the dense Vec<V> value slot (up to 2x amortized capacity).
            r.charge_budget(Some(
                2 * (size_of::<(String, u32)>() + size_of::<V>()) + PER_VALUE,
            ))?;
            map.insert(key.to_owned(), value)
                .map_err(|_| JsonError::TooLarge)
        })?;
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_escapes_and_surrogate_pairs() {
        let parsed = parse_str(
            r#""hello\n\"world\"\/\b\f\r\t\\ \u0041 \uD83D\uDE00""#,
            None,
            JsonReader::read_string,
        )
        .expect("valid string");
        assert_eq!(parsed, "hello\n\"world\"/\u{0008}\u{000C}\r\t\\ A 😀");
    }

    #[test]
    fn rejects_invalid_strings_and_surrogates() {
        for bad in [
            r#""unpaired high \uD800""#,
            r#""unpaired high followed by text \uD800abc""#,
            r#""high + non-low \uD800\u0041""#,
            r#""unpaired low \uDC00""#,
            r#""bad escape \x41""#,
            "\"raw\nnewline\"",
            "\"raw\x00nul\"",
            r#""unterminated"#,
        ] {
            assert_eq!(
                parse_str(bad, None, JsonReader::read_string),
                Err(JsonError::Syntax),
                "should reject {bad:?}"
            );
        }
    }

    #[test]
    fn distinguishes_syntax_and_data_errors() {
        // Valid JSON of wrong type -> Data
        assert_eq!(
            parse_str("123", None, JsonReader::read_string),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("true", None, JsonReader::read_usize),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("-1", None, JsonReader::read_usize),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("-0", None, JsonReader::read_usize),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("1.0", None, JsonReader::read_usize),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("1e2", None, JsonReader::read_usize),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("1e400", None, JsonReader::read_f32),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("[1, 2]", None, JsonReader::read_f32_array::<3>),
            Err(JsonError::Data)
        );
        assert_eq!(
            parse_str("[1, 2, 3, 4]", None, JsonReader::read_f32_array::<3>),
            Err(JsonError::Data)
        );

        // Invalid JSON -> Syntax
        assert_eq!(
            parse_str("tru", None, JsonReader::read_string),
            Err(JsonError::Syntax)
        );
        assert_eq!(
            parse_str("01", None, JsonReader::read_f32),
            Err(JsonError::Syntax)
        );
        assert_eq!(
            parse_str("1.", None, JsonReader::read_f32),
            Err(JsonError::Syntax)
        );
        assert_eq!(
            parse_str("[1, 2,]", None, JsonReader::read_f32_array::<2>),
            Err(JsonError::Syntax)
        );
        assert_eq!(
            parse_str("123 456", None, JsonReader::read_usize),
            Err(JsonError::Syntax)
        );
    }

    #[test]
    fn enforces_recursion_depth_limit() {
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse_str(&ok, None, JsonReader::skip_value).is_ok());

        let too_deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert_eq!(
            parse_str(&too_deep, None, JsonReader::skip_value),
            Err(JsonError::Syntax)
        );
    }

    #[test]
    fn list_and_map_respect_budget() {
        let tiny = Budget::new(32);
        let err = parse_str("[1,2,3,4,5,6,7,8,9,10]", Some(&tiny), |r| {
            r.read_list(JsonReader::read_usize)
        });
        assert!(matches!(err, Err(JsonError::TooLarge)));

        let tiny_map = Budget::new(32);
        let err = parse_str(r#"{"a":1,"b":2}"#, Some(&tiny_map), |r| {
            r.read_map(JsonReader::read_usize)
        });
        assert!(matches!(err, Err(JsonError::TooLarge)));
    }
}
