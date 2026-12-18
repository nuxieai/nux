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
const FIRST_ROOM: usize = 64;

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

    /// How many bytes are left.
    pub fn left(&self) -> usize {
        self.bytes.len()
    }

    /// The end: nothing may be left.
    pub fn finish(self) -> Result<(), E> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(FormError::Trailing { left: self.bytes.len() }.into())
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], E> {
        match self.bytes.split_at_checked(count) {
            Some((taken, rest)) => {
                self.bytes = rest;
                Ok(taken)
            }
            None => Err(FormError::Truncated {
                needed: count,
                left: self.bytes.len(),
            }
            .into()),
        }
    }

    /// The next `N` bytes as they are.
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], E> {
        let left = self.bytes.len();
        <[u8; N]>::try_from(self.take(N)?).map_err(|_| FormError::Truncated { needed: N, left }.into())
    }

    pub fn u8(&mut self) -> Result<u8, E> {
        Ok(u8::from_le_bytes(self.array()?))
    }

    pub fn u16(&mut self) -> Result<u16, E> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32, E> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64, E> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub fn i64(&mut self) -> Result<i64, E> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    /// A number by its bits; bits that are not a finite number are refused.
    pub fn number(&mut self) -> Result<Number, E> {
        let bits = self.u64()?;
        Number::new(f64::from_bits(bits)).ok_or_else(|| FormError::BadNumber { bits }.into())
    }

    /// A double by its bits, whatever they are: where a non-finite number
    /// is the loader's to refuse, not the form's.
    pub fn float(&mut self) -> Result<f64, E> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// A yes or no: 0 or 1, nothing else.
    pub fn flag(&mut self) -> Result<bool, E> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            found => Err(FormError::BadFlag { found }.into()),
        }
    }

    /// An optional: its mark, then, when the mark is 1, what `inside` reads.
    pub fn optional<T>(&mut self, inside: impl FnOnce(&mut Reader<'a, E>) -> Result<T, E>) -> Result<Option<T>, E> {
        if self.flag()? { inside(self).map(Some) } else { Ok(None) }
    }

    /// A length: refused past `most`, and refused as cut short when `each`
    /// bytes, at least, for every item would pass the bytes left.
    pub fn len(&mut self, field: &'static str, most: u32, each: usize) -> Result<usize, E> {
        let length = self.u32()?;
        let too_long = || FormError::TooLong {
            field,
            length: u64::from(length),
            most,
        };
        if length > most {
            return Err(too_long().into());
        }
        let length = usize::try_from(length).map_err(|_| too_long())?;
        let needed = length.saturating_mul(each);
        if needed > self.bytes.len() {
            return Err(FormError::Truncated {
                needed,
                left: self.bytes.len(),
            }
            .into());
        }
        Ok(length)
    }

    /// A text: its length in bytes, then its UTF-8.
    pub fn text(&mut self, field: &'static str, most: u32) -> Result<String, E> {
        let length = self.len(field, most, 1)?;
        let bytes = self.take(length)?;
        core::str::from_utf8(bytes).map(str::to_owned).map_err(|_| FormError::BadText.into())
    }

    /// Bytes as they are: their length, then that many.
    pub fn bytes(&mut self, field: &'static str, most: u32) -> Result<Vec<u8>, E> {
        let length = self.len(field, most, 1)?;
        Ok(self.take(length)?.to_vec())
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
