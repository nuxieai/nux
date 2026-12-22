//! Writing the form's parts: whole numbers, a number by its bits, a yes or
//! no, an optional's mark, a text with its length, and a list's length.
//!
//! Every whole number is little-endian. A writer refuses what a reader
//! would refuse (a length over its bound, a value nested too deep), so
//! whatever encodes also decodes. As a reader does, a writer gives its
//! caller's error, `E`.

use core::marker::PhantomData;

use super::FormError;
use crate::value::Number;

#[cold]
#[inline(never)]
fn err_too_long(field: &'static str, length: usize, most: u32) -> FormError {
    FormError::TooLong {
        field,
        length: u64::try_from(length).unwrap_or(u64::MAX),
        most,
    }
}

#[inline(never)]
pub(super) fn raw_write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

#[inline(never)]
pub(super) fn raw_write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

#[inline(never)]
pub(super) fn raw_write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

#[inline(never)]
pub(super) fn raw_write_len(out: &mut Vec<u8>, field: &'static str, length: usize, most: u32) -> Result<(), FormError> {
    match u32::try_from(length) {
        Ok(length) if length <= most => {
            raw_write_u32(out, length);
            Ok(())
        }
        _ => Err(err_too_long(field, length, most)),
    }
}

#[inline(never)]
pub(super) fn raw_write_text(out: &mut Vec<u8>, field: &'static str, text: &str, most: u32) -> Result<(), FormError> {
    raw_write_len(out, field, text.len(), most)?;
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

/// The bytes written so far.
pub struct Writer<E> {
    out: Vec<u8>,
    error: PhantomData<fn() -> E>,
}

impl<E> Default for Writer<E> {
    fn default() -> Writer<E> {
        Writer {
            out: Vec::new(),
            error: PhantomData,
        }
    }
}

impl<E: From<FormError>> Writer<E> {
    /// A writer that has written nothing.
    pub fn new() -> Writer<E> {
        Writer::default()
    }

    pub(super) fn raw_out_mut(&mut self) -> &mut Vec<u8> {
        &mut self.out
    }

    pub fn finish(self) -> Vec<u8> {
        self.out
    }

    /// Bytes as they are, such as a header's magic.
    pub fn raw(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    pub fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    #[inline]
    pub fn u16(&mut self, value: u16) {
        raw_write_u16(&mut self.out, value);
    }

    #[inline]
    pub fn u32(&mut self, value: u32) {
        raw_write_u32(&mut self.out, value);
    }

    #[inline]
    pub fn u64(&mut self, value: u64) {
        raw_write_u64(&mut self.out, value);
    }

    #[inline]
    pub fn i64(&mut self, value: i64) {
        raw_write_u64(&mut self.out, value.cast_unsigned());
    }

    /// A number by its bits, so `-0.0` stays `-0.0`.
    #[inline]
    pub fn number(&mut self, value: Number) {
        self.u64(value.get().to_bits());
    }

    /// A double by its bits, whatever they are.
    #[inline]
    pub fn float(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    /// A yes or no: 1 or 0.
    #[inline]
    pub fn flag(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    /// An optional's mark: 1 when something follows, 0 when nothing does.
    /// Returns what it was handed, so a caller writes the inside after it.
    pub fn mark<T>(&mut self, value: Option<T>) -> Option<T> {
        self.flag(value.is_some());
        value
    }

    /// A length, refused past `most`.
    #[inline]
    pub fn len(&mut self, field: &'static str, length: usize, most: u32) -> Result<(), E> {
        raw_write_len(&mut self.out, field, length, most).map_err(Into::into)
    }

    /// A text: its length in bytes, then its UTF-8.
    #[inline]
    pub fn text(&mut self, field: &'static str, text: &str, most: u32) -> Result<(), E> {
        raw_write_text(&mut self.out, field, text, most).map_err(Into::into)
    }

    /// A list: its length, then each item as `item` writes it.
    pub fn list<T>(
        &mut self,
        field: &'static str,
        items: &[T],
        most: u32,
        mut item: impl FnMut(&mut Writer<E>, &T) -> Result<(), E>,
    ) -> Result<(), E> {
        self.len(field, items.len(), most)?;
        for each in items {
            item(self, each)?;
        }
        Ok(())
    }
}
