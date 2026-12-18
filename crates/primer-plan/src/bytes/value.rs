//! A value: one tag byte for its case, then the case's body.
//!
//! The tags are this table, written by hand. Reading and writing both
//! count depth as the machine measures it (a value with nothing inside is
//! depth 1), and refuse a value deeper than `MAX_VALUE_DEPTH`, so neither
//! recurses past it. A plan's data pool and `nux-wire`'s records hold
//! values in this one form.

use super::FormError;
use super::read::Reader;
use super::write::Writer;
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

/// Write a value at depth 1.
pub fn write<E: From<FormError>>(w: &mut Writer<E>, value: &Value) -> Result<(), E> {
    write_at(w, value, 1)
}

fn write_at<E: From<FormError>>(w: &mut Writer<E>, value: &Value, depth: u32) -> Result<(), E> {
    if depth > MAX_VALUE_DEPTH {
        return Err(FormError::TooDeep { most: MAX_VALUE_DEPTH }.into());
    }
    let inner = depth.saturating_add(1);
    match value {
        Value::Number(number) => {
            w.u8(tag::NUMBER);
            w.number(*number);
        }
        Value::Bool(yes) => {
            w.u8(tag::BOOL);
            w.flag(*yes);
        }
        Value::Text(text) => {
            w.u8(tag::TEXT);
            w.text("text", text, MOST_ITEMS)?;
        }
        Value::None => w.u8(tag::NONE),
        Value::Some(held) => {
            w.u8(tag::SOME);
            write_at(w, held, inner)?;
        }
        Value::Record(fields) => {
            w.u8(tag::RECORD);
            w.list("record fields", fields, MOST_ITEMS, |w, field| write_at(w, field, inner))?;
        }
        Value::List(items) => {
            w.u8(tag::LIST);
            w.list("list items", items, MOST_ITEMS, |w, item| write_at(w, item, inner))?;
        }
        Value::Duration(ms) => {
            w.u8(tag::DURATION);
            w.i64(*ms);
        }
        Value::Moment(ms) => {
            w.u8(tag::MOMENT);
            w.i64(*ms);
        }
    }
    Ok(())
}

/// Read a value at depth 1.
pub fn read<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Value, E> {
    read_at(r, 1)
}

fn read_at<E: From<FormError>>(r: &mut Reader<'_, E>, depth: u32) -> Result<Value, E> {
    if depth > MAX_VALUE_DEPTH {
        return Err(FormError::TooDeep { most: MAX_VALUE_DEPTH }.into());
    }
    let inner = depth.saturating_add(1);
    Ok(match r.u8()? {
        tag::NUMBER => Value::Number(r.number()?),
        tag::BOOL => Value::Bool(r.flag()?),
        tag::TEXT => Value::Text(r.text("text", MOST_ITEMS)?),
        tag::NONE => Value::None,
        tag::SOME => Value::Some(Box::new(read_at(r, inner)?)),
        tag::RECORD => Value::Record(r.list("record fields", MOST_ITEMS, VALUE_BYTES, |r| read_at(r, inner))?),
        tag::LIST => Value::List(r.list("list items", MOST_ITEMS, VALUE_BYTES, |r| read_at(r, inner))?),
        tag::DURATION => Value::Duration(r.i64()?),
        tag::MOMENT => Value::Moment(r.i64()?),
        found => return Err(FormError::UnknownValueTag { found }.into()),
    })
}

/// A list of values, as a record's slots or a send's arguments are held.
pub fn write_list<E: From<FormError>>(w: &mut Writer<E>, field: &'static str, values: &[Value], most: u32) -> Result<(), E> {
    w.list(field, values, most, |w, value| write(w, value))
}

pub fn read_list<E: From<FormError>>(r: &mut Reader<'_, E>, field: &'static str, most: u32) -> Result<Vec<Value>, E> {
    r.list(field, most, VALUE_BYTES, read)
}

/// An optional value: its mark, then the value.
pub fn write_optional<E: From<FormError>>(w: &mut Writer<E>, value: Option<&Value>) -> Result<(), E> {
    match w.mark(value) {
        Some(value) => write(w, value),
        None => Ok(()),
    }
}

pub fn read_optional<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Option<Value>, E> {
    r.optional(read)
}
