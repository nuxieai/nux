//! Reading the form's parts, the other half of `write.rs`.
//!
//! Every length is checked against its bound and against the bytes left
//! before anything is allocated for it, so a list is never given room for
//! more items than the bytes could hold. A reader that reaches the end
//! with bytes left over refuses them.
//!
//! A reader gives its caller's error, `E`: a part that does not read is a
//! [`FormError`], turned into `E`, so a format built on these parts (a
//! plan, `nux-wire`'s record) reads its own cases and the parts with one
//! error type.

use core::marker::PhantomData;

use super::FormError;
use crate::value::Number;

/// The most items a list makes room for before it reads them.
pub(super) const FIRST_ROOM: usize = 64;

#[cold]
#[inline(never)]
fn err_truncated(needed: usize, left: usize) -> FormError {
    FormError::Truncated { needed, left }
}

#[cold]
#[inline(never)]
fn err_too_long(field: &'static str, length: u32, most: u32) -> FormError {
    FormError::TooLong {
        field,
        length: u64::from(length),
        most,
    }
}

#[cold]
#[inline(never)]
fn err_bad_flag(found: u8) -> FormError {
    FormError::BadFlag { found }
}

#[cold]
#[inline(never)]
fn err_bad_number(bits: u64) -> FormError {
    FormError::BadNumber { bits }
}

#[cold]
#[inline(never)]
fn err_bad_text() -> FormError {
    FormError::BadText
}

#[cold]
#[inline(never)]
fn err_trailing(left: usize) -> FormError {
    FormError::Trailing { left }
}

#[inline(never)]
pub(super) fn raw_finish(bytes: &[u8]) -> Result<(), FormError> {
    if bytes.is_empty() {
        Ok(())
    } else {
        Err(err_trailing(bytes.len()))
    }
}

#[inline(never)]
pub(super) fn raw_take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8], FormError> {
    match bytes.split_at_checked(count) {
        Some((taken, rest)) => {
            *bytes = rest;
            Ok(taken)
        }
        None => Err(err_truncated(count, bytes.len())),
    }
}

#[inline(never)]
pub(super) fn raw_u8(bytes: &mut &[u8]) -> Result<u8, FormError> {
    let taken = raw_take(bytes, 1)?;
    Ok(taken.first().copied().unwrap_or(0))
}

#[inline(never)]
pub(super) fn raw_u16(bytes: &mut &[u8]) -> Result<u16, FormError> {
    let taken = raw_take(bytes, 2)?;
    let arr: [u8; 2] = taken.try_into().map_err(|_| err_truncated(2, 0))?;
    Ok(u16::from_le_bytes(arr))
}

#[inline(never)]
pub(super) fn raw_u32(bytes: &mut &[u8]) -> Result<u32, FormError> {
    let taken = raw_take(bytes, 4)?;
    let arr: [u8; 4] = taken.try_into().map_err(|_| err_truncated(4, 0))?;
    Ok(u32::from_le_bytes(arr))
}

#[inline(never)]
pub(super) fn raw_u64(bytes: &mut &[u8]) -> Result<u64, FormError> {
    let taken = raw_take(bytes, 8)?;
    let arr: [u8; 8] = taken.try_into().map_err(|_| err_truncated(8, 0))?;
    Ok(u64::from_le_bytes(arr))
}

#[inline(never)]
pub(super) fn raw_i64(bytes: &mut &[u8]) -> Result<i64, FormError> {
    let taken = raw_take(bytes, 8)?;
    let arr: [u8; 8] = taken.try_into().map_err(|_| err_truncated(8, 0))?;
    Ok(i64::from_le_bytes(arr))
}

#[inline(never)]
pub(super) fn raw_number(bytes: &mut &[u8]) -> Result<Number, FormError> {
    let bits = raw_u64(bytes)?;
    Number::new(f64::from_bits(bits)).ok_or_else(|| err_bad_number(bits))
}

#[inline(never)]
pub(super) fn raw_flag(bytes: &mut &[u8]) -> Result<bool, FormError> {
    match raw_u8(bytes)? {
        0 => Ok(false),
        1 => Ok(true),
        found => Err(err_bad_flag(found)),
    }
}

#[inline(never)]
pub(super) fn raw_len(bytes: &mut &[u8], field: &'static str, most: u32, each: usize) -> Result<usize, FormError> {
    let length = raw_u32(bytes)?;
    if length > most {
        return Err(err_too_long(field, length, most));
    }
    let length = usize::try_from(length).map_err(|_| err_too_long(field, length, most))?;
    let needed = length.saturating_mul(each);
    if needed > bytes.len() {
        return Err(err_truncated(needed, bytes.len()));
    }
    Ok(length)
}

#[inline(never)]
pub(super) fn raw_text(bytes: &mut &[u8], field: &'static str, most: u32) -> Result<String, FormError> {
    let length = raw_len(bytes, field, most, 1)?;
    let taken = raw_take(bytes, length)?;
    core::str::from_utf8(taken).map(str::to_owned).map_err(|_| err_bad_text())
}

#[inline(never)]
pub(super) fn raw_bytes(bytes: &mut &[u8], field: &'static str, most: u32) -> Result<Vec<u8>, FormError> {
    let length = raw_len(bytes, field, most, 1)?;
    Ok(raw_take(bytes, length)?.to_vec())
}

/// The bytes not read yet.
pub struct Reader<'a, E> {
    bytes: &'a [u8],
    error: PhantomData<fn() -> E>,
}

impl<'a, E: From<FormError>> Reader<'a, E> {
    /// A reader at the start of `bytes`.
    pub fn new(bytes: &'a [u8]) -> Reader<'a, E> {
        Reader {
            bytes,
            error: PhantomData,
        }
    }

    pub(super) fn raw_bytes_mut(&mut self) -> &mut &'a [u8] {
        &mut self.bytes
    }

    /// How many bytes are left.
    pub fn left(&self) -> usize {
        self.bytes.len()
    }

    /// The end: nothing may be left.
    pub fn finish(self) -> Result<(), E> {
        raw_finish(self.bytes).map_err(Into::into)
    }

    /// The next `N` bytes as they are.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], E> {
        let taken = raw_take(&mut self.bytes, N).map_err(Into::into)?;
        <[u8; N]>::try_from(taken).map_err(|_| err_truncated(N, 0).into())
    }

    #[inline]
    pub fn u8(&mut self) -> Result<u8, E> {
        raw_u8(&mut self.bytes).map_err(Into::into)
    }

    #[inline]
    pub fn u16(&mut self) -> Result<u16, E> {
        raw_u16(&mut self.bytes).map_err(Into::into)
    }

    #[inline]
    pub fn u32(&mut self) -> Result<u32, E> {
        raw_u32(&mut self.bytes).map_err(Into::into)
    }

    #[inline]
    pub fn u64(&mut self) -> Result<u64, E> {
        raw_u64(&mut self.bytes).map_err(Into::into)
    }

    #[inline]
    pub fn i64(&mut self) -> Result<i64, E> {
        raw_i64(&mut self.bytes).map_err(Into::into)
    }

    /// A number by its bits; bits that are not a finite number are refused.
    #[inline]
    pub fn number(&mut self) -> Result<Number, E> {
        raw_number(&mut self.bytes).map_err(Into::into)
    }

    /// A double by its bits, whatever they are: where a non-finite number
    /// is the loader's to refuse, not the form's.
    #[inline]
    pub fn float(&mut self) -> Result<f64, E> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// A yes or no: 0 or 1, nothing else.
    #[inline]
    pub fn flag(&mut self) -> Result<bool, E> {
        raw_flag(&mut self.bytes).map_err(Into::into)
    }

    /// An optional: its mark, then, when the mark is 1, what `inside` reads.
    pub fn optional<T>(&mut self, inside: impl FnOnce(&mut Reader<'a, E>) -> Result<T, E>) -> Result<Option<T>, E> {
        if self.flag()? { inside(self).map(Some) } else { Ok(None) }
    }

    /// A length: refused past `most`, and refused as cut short when `each`
    /// bytes, at least, for every item would pass the bytes left.
    #[inline]
    pub fn len(&mut self, field: &'static str, most: u32, each: usize) -> Result<usize, E> {
        raw_len(&mut self.bytes, field, most, each).map_err(Into::into)
    }

    /// A text: its length in bytes, then its UTF-8.
    #[inline]
    pub fn text(&mut self, field: &'static str, most: u32) -> Result<String, E> {
        raw_text(&mut self.bytes, field, most).map_err(Into::into)
    }

    /// Bytes as they are: their length, then that many.
    #[inline]
    pub fn bytes(&mut self, field: &'static str, most: u32) -> Result<Vec<u8>, E> {
        raw_bytes(&mut self.bytes, field, most).map_err(Into::into)
    }

    /// A list: its length, then each item as `item` reads it. `each` is the
    /// fewest bytes one item takes, so a length the bytes left could not
    /// hold is refused before anything is made.
    pub fn list<T>(
        &mut self,
        field: &'static str,
        most: u32,
        each: usize,
        mut item: impl FnMut(&mut Reader<'a, E>) -> Result<T, E>,
    ) -> Result<Vec<T>, E> {
        let length = self.len(field, most, each)?;
        // Room for a few items at first, more as they are read: lists
        // nested in one another may each claim the same bytes left, so
        // room for all of each would add up past what the bytes hold.
        let mut items = Vec::with_capacity(length.min(FIRST_ROOM));
        for _ in 0..length {
            items.push(item(self)?);
        }
        Ok(items)
    }
}
