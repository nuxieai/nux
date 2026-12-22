//! A value: one tag byte for its case, then the case's body.
//!
//! The tags are this table, written by hand. Reading and writing both
//! count depth as the machine measures it (a value with nothing inside is
//! depth 1), and refuse a value deeper than `MAX_VALUE_DEPTH`, so neither
//! recurses past it. A plan's data pool and `nux-wire`'s records hold
//! values in this one form.

use super::FormError;
use super::read::{FIRST_ROOM, Reader, raw_flag, raw_i64, raw_len, raw_number, raw_text, raw_u8};
use super::write::{Writer, raw_write_len, raw_write_text, raw_write_u64};
use crate::limits::{MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
use crate::value::Value;

/// The tags of a value's nine cases. Tag 8 is retired and read as unknown.
pub mod tag {
    pub const NUMBER: u8 = 1;
    pub const BOOL: u8 = 2;
    pub const TEXT: u8 = 3;
    pub const NONE: u8 = 4;
    pub const SOME: u8 = 5;
    pub const RECORD: u8 = 6;
    pub const LIST: u8 = 7;
    pub const DURATION: u8 = 9;
    pub const MOMENT: u8 = 10;
}

/// The longest text in a value, in bytes, and the most items in a shape or
/// a list: each byte of text and each item is a unit of a value's size, so
/// neither can pass `MAX_VALUE_SIZE`.
pub const MOST_ITEMS: u32 = MAX_VALUE_SIZE;

/// The fewest bytes a value takes: its tag (`none`).
pub const VALUE_BYTES: usize = 1;

#[inline(never)]
fn write_at_form(out: &mut Vec<u8>, value: &Value, depth: u32) -> Result<(), FormError> {
    if depth > MAX_VALUE_DEPTH {
        return Err(FormError::TooDeep { most: MAX_VALUE_DEPTH });
    }
    let inner = depth.saturating_add(1);
    match value {
        Value::Number(number) => {
            out.push(tag::NUMBER);
            raw_write_u64(out, number.get().to_bits());
        }
        Value::Bool(yes) => {
            out.push(tag::BOOL);
            out.push(u8::from(*yes));
        }
        Value::Text(text) => {
            out.push(tag::TEXT);
            raw_write_text(out, "text", text, MOST_ITEMS)?;
        }
        Value::None => out.push(tag::NONE),
        Value::Some(held) => {
            out.push(tag::SOME);
            write_at_form(out, held, inner)?;
        }
        Value::Record(fields) => {
            out.push(tag::RECORD);
            raw_write_len(out, "record fields", fields.len(), MOST_ITEMS)?;
            for field in fields {
                write_at_form(out, field, inner)?;
            }
        }
        Value::List(items) => {
            out.push(tag::LIST);
            raw_write_len(out, "list items", items.len(), MOST_ITEMS)?;
            for item in items {
                write_at_form(out, item, inner)?;
            }
        }
        Value::Duration(ms) => {
            out.push(tag::DURATION);
            raw_write_u64(out, ms.cast_unsigned());
        }
        Value::Moment(ms) => {
            out.push(tag::MOMENT);
            raw_write_u64(out, ms.cast_unsigned());
        }
    }
    Ok(())
}

/// Write a value at depth 1.
#[inline]
pub fn write<E: From<FormError>>(w: &mut Writer<E>, value: &Value) -> Result<(), E> {
    write_at_form(w.raw_out_mut(), value, 1).map_err(Into::into)
}

#[inline(never)]
fn read_list_form(bytes: &mut &[u8], field: &'static str, most: u32, depth: u32) -> Result<Vec<Value>, FormError> {
    let length = raw_len(bytes, field, most, VALUE_BYTES)?;
    let mut items = Vec::with_capacity(length.min(FIRST_ROOM));
    for _ in 0..length {
        items.push(read_at_form(bytes, depth)?);
    }
    Ok(items)
}

#[inline(never)]
pub(super) fn read_at_form(bytes: &mut &[u8], depth: u32) -> Result<Value, FormError> {
    if depth > MAX_VALUE_DEPTH {
        return Err(FormError::TooDeep { most: MAX_VALUE_DEPTH });
    }
    let inner = depth.saturating_add(1);
    Ok(match raw_u8(bytes)? {
        tag::NUMBER => Value::Number(raw_number(bytes)?),
        tag::BOOL => Value::Bool(raw_flag(bytes)?),
        tag::TEXT => Value::Text(raw_text(bytes, "text", MOST_ITEMS)?),
        tag::NONE => Value::None,
        tag::SOME => Value::Some(Box::new(read_at_form(bytes, inner)?)),
        tag::RECORD => Value::Record(read_list_form(bytes, "record fields", MOST_ITEMS, inner)?),
        tag::LIST => Value::List(read_list_form(bytes, "list items", MOST_ITEMS, inner)?),
        tag::DURATION => Value::Duration(raw_i64(bytes)?),
        tag::MOMENT => Value::Moment(raw_i64(bytes)?),
        found => return Err(FormError::UnknownValueTag { found }),
    })
}

/// Read a value at depth 1.
#[inline]
pub fn read<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Value, E> {
    read_at_form(r.raw_bytes_mut(), 1).map_err(Into::into)
}

/// A list of values, as a record's slots or a send's arguments are held.
#[inline]
pub fn write_list<E: From<FormError>>(w: &mut Writer<E>, field: &'static str, values: &[Value], most: u32) -> Result<(), E> {
    let out = w.raw_out_mut();
    raw_write_len(out, field, values.len(), most).map_err(Into::into)?;
    for value in values {
        write_at_form(out, value, 1).map_err(Into::into)?;
    }
    Ok(())
}

#[inline]
pub fn read_list<E: From<FormError>>(r: &mut Reader<'_, E>, field: &'static str, most: u32) -> Result<Vec<Value>, E> {
    read_list_form(r.raw_bytes_mut(), field, most, 1).map_err(Into::into)
}

/// An optional value: its mark, then the value.
#[inline]
pub fn write_optional<E: From<FormError>>(w: &mut Writer<E>, value: Option<&Value>) -> Result<(), E> {
    match w.mark(value) {
        Some(value) => write(w, value),
        None => Ok(()),
    }
}

#[inline]
pub fn read_optional<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Option<Value>, E> {
    if r.flag()? {
        read(r).map(Some)
    } else {
        Ok(None)
    }
}
