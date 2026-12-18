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

    pub fn u16(&mut self, value: u16) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    pub fn i64(&mut self, value: i64) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    /// A number by its bits, so `-0.0` stays `-0.0`.
    pub fn number(&mut self, value: Number) {
        self.u64(value.get().to_bits());
    }

    /// A double by its bits, whatever they are.
    pub fn float(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    /// A yes or no: 1 or 0.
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
    pub fn len(&mut self, field: &'static str, length: usize, most: u32) -> Result<(), E> {
        match u32::try_from(length) {
            Ok(length) if length <= most => {
                self.u32(length);
                Ok(())
            }
            _ => Err(FormError::TooLong {
                field,
                length: u64::try_from(length).unwrap_or(u64::MAX),
                most,
            }
            .into()),
        }
    }

    /// A text: its length in bytes, then its UTF-8.
    pub fn text(&mut self, field: &'static str, text: &str, most: u32) -> Result<(), E> {
        self.len(field, text.len(), most)?;
        self.out.extend_from_slice(text.as_bytes());
        Ok(())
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
