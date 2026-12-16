use alloc::vec::Vec;
use nux_luau_common::records::dense_hash_map::DenseHashMap;

use crate::enums::type_constant_folding::Type;

/// Compact, `Copy`, `Drop`-free handle to a byte slice stored inside a
/// [`ConstStringPool`].
///
/// `source == 0` addresses the pool's owned byte buffer (synthesized folded
/// strings and copied FFI callback strings). `source >= 1` addresses the
/// `(source - 1)`-th borrowed AST-arena slice without copying or hashing
/// literal bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConstStrId {
    pub(crate) source: u32,
    pub(crate) start: u32,
    pub(crate) len: u32,
}

impl ConstStrId {
    pub const EMPTY: Self = Self {
        source: 0,
        start: 0,
        len: 0,
    };
}

impl nux_luau_common::records::dense_hash_table::DenseDefault for ConstStrId {
    fn dense_default() -> Self {
        Self::EMPTY
    }
}

/// Append-only string storage backing `ConstantData::String(ConstStrId)` values
/// for the lifetime of a compilation.
///
/// AST-owned string literals are borrowed directly from the parser arena in
/// `borrowed` (zero copy, zero content hashing); only synthesized folded
/// strings and C-callback strings are copied into `bytes`.
#[derive(Debug)]
pub struct ConstStringPool<'a> {
    bytes: Vec<u8>,
    dedup: DenseHashMap<u64, ConstStrId>,
    borrowed: Vec<&'a [u8]>,
}

impl Default for ConstStringPool<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> ConstStringPool<'a> {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;

    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            dedup: DenseHashMap::new(0),
            borrowed: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn owned_byte_len(&self) -> usize {
        self.bytes.len()
    }

    #[inline]
    fn hash_bytes(bytes: &[u8]) -> u64 {
        let mut h = Self::FNV_OFFSET;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(Self::FNV_PRIME);
        }
        h | 1
    }

    #[inline]
    fn hash_two(a: &[u8], b: &[u8]) -> u64 {
        let mut h = Self::FNV_OFFSET;
        for &byte in a.iter().chain(b.iter()) {
            h ^= u64::from(byte);
            h = h.wrapping_mul(Self::FNV_PRIME);
        }
        h | 1
    }

    #[inline]
    pub fn get(&self, id: ConstStrId) -> &[u8] {
        if id.len == 0 {
            return &[];
        }
        let start = id.start as usize;
        let Some(end) = start.checked_add(id.len as usize) else {
            return &[];
        };
        if id.source == 0 {
            self.bytes.get(start..end).unwrap_or(&[])
        } else {
            self.borrowed
                .get(id.source.saturating_sub(1) as usize)
                .and_then(|slice| slice.get(start..end))
                .unwrap_or(&[])
        }
    }

    /// Register a borrowed AST-owned byte slice without copying or hashing its
    /// contents. Scoped `pub(crate)` so only the compiler's arena-bound folding
    /// passes can attach parser-arena slices to the compilation's pool.
    pub(crate) fn push_borrowed(&mut self, bytes: &'a [u8]) -> Option<ConstStrId> {
        if bytes.is_empty() {
            return Some(ConstStrId::EMPTY);
        }
        let len = u32::try_from(bytes.len()).ok()?;
        let source = u32::try_from(self.borrowed.len().checked_add(1)?).ok()?;
        self.borrowed.push(bytes);
        Some(ConstStrId {
            source,
            start: 0,
            len,
        })
    }

    pub fn intern_bytes(&mut self, bytes: &[u8]) -> Option<ConstStrId> {
        if bytes.is_empty() {
            return Some(ConstStrId::EMPTY);
        }
        let hash = Self::hash_bytes(bytes);
        if let Some(&existing) = self.dedup.find(&hash) {
            if self.get(existing) == bytes {
                return Some(existing);
            }
        }
        let start = u32::try_from(self.bytes.len()).ok()?;
        let len = u32::try_from(bytes.len()).ok()?;
        start.checked_add(len)?;
        self.bytes.extend_from_slice(bytes);
        let id = ConstStrId {
            source: 0,
            start,
            len,
        };
        *self.dedup.get_or_insert(hash) = id;
        Some(id)
    }

    pub fn subslice(&self, id: ConstStrId, offset: u32, len: u32) -> Option<ConstStrId> {
        if len == 0 {
            return Some(ConstStrId::EMPTY);
        }
        let end_offset = offset.checked_add(len)?;
        if end_offset > id.len {
            return None;
        }
        let start = id.start.checked_add(offset)?;
        let end = (start as usize).checked_add(len as usize)?;
        let backing_len = if id.source == 0 {
            self.bytes.len()
        } else {
            self.borrowed
                .get(id.source.saturating_sub(1) as usize)?
                .len()
        };
        if end > backing_len {
            return None;
        }
        Some(ConstStrId {
            source: id.source,
            start,
            len,
        })
    }

    pub fn concat(&mut self, a: ConstStrId, b: ConstStrId) -> Option<ConstStrId> {
        if a.len == 0 {
            return Some(b);
        }
        if b.len == 0 {
            return Some(a);
        }
        let a_bytes = self.get(a);
        let b_bytes = self.get(b);
        if a_bytes.len() != a.len as usize || b_bytes.len() != b.len as usize {
            return None;
        }
        let total_len = a_bytes.len().checked_add(b_bytes.len())?;
        let len_u32 = u32::try_from(total_len).ok()?;
        let hash = Self::hash_two(a_bytes, b_bytes);
        if let Some(&existing) = self.dedup.find(&hash) {
            let existing_bytes = self.get(existing);
            if existing_bytes.len() == total_len
                && existing_bytes.get(..a_bytes.len()) == Some(a_bytes)
                && existing_bytes.get(a_bytes.len()..) == Some(b_bytes)
            {
                return Some(existing);
            }
        }
        let cur_len = self.bytes.len();
        let start = u32::try_from(cur_len).ok()?;
        start.checked_add(len_u32)?;
        self.bytes.reserve(total_len);

        if a.source == 0 {
            let a_start = a.start as usize;
            let a_end = a_start.checked_add(a.len as usize)?;
            if a_end > cur_len {
                return None;
            }
            self.bytes.extend_from_within(a_start..a_end);
        } else {
            let slice = self
                .borrowed
                .get(a.source.saturating_sub(1) as usize)
                .and_then(|s| {
                    s.get(a.start as usize..(a.start as usize).checked_add(a.len as usize)?)
                })?;
            self.bytes.extend_from_slice(slice);
        }

        if b.source == 0 {
            let b_start = b.start as usize;
            let b_end = b_start.checked_add(b.len as usize)?;
            if b_end > cur_len {
                return None;
            }
            self.bytes.extend_from_within(b_start..b_end);
        } else {
            let slice = self
                .borrowed
                .get(b.source.saturating_sub(1) as usize)
                .and_then(|s| {
                    s.get(b.start as usize..(b.start as usize).checked_add(b.len as usize)?)
                })?;
            self.bytes.extend_from_slice(slice);
        }

        let id = ConstStrId {
            source: 0,
            start,
            len: len_u32,
        };
        *self.dedup.get_or_insert(hash) = id;
        Some(id)
    }
}

/// Backing target of the opaque `CompileConstant` pointer handed to
/// `library_member_constant_cb` and populated by `set_compile_constant_*`.
pub(crate) struct CompileConstantSlot<'a, 'pool> {
    pub(crate) constant: Constant,
    pub(crate) const_strings: &'a mut ConstStringPool<'pool>,
}

#[derive(Debug, Clone, Copy)]
pub struct Constant {
    pub(crate) r#type: Type,
    pub(crate) data: ConstantData,
}

#[derive(Debug, Clone, Copy, Default)]
pub enum ConstantData {
    #[default]
    None,
    Boolean(bool),
    Number(f64),
    Integer64(i64),
    Vectorf([f32; 4]),
    Vectord([f64; 4]),
    Table(usize),
    String(ConstStrId),
    StringLengthOverflow,
}

impl ConstantData {
    #[inline]
    pub(crate) fn as_bool(self) -> bool {
        match self {
            Self::Boolean(v) => v,
            _ => false,
        }
    }

    #[inline]
    pub(crate) fn as_number(self) -> f64 {
        match self {
            Self::Number(v) => v,
            _ => 0.0,
        }
    }

    #[inline]
    pub(crate) fn as_integer64(self) -> i64 {
        match self {
            Self::Integer64(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_vectorf(self) -> [f32; 4] {
        match self {
            Self::Vectorf(v) => v,
            _ => [0.0; 4],
        }
    }

    #[inline]
    pub(crate) fn as_vectord(self) -> [f64; 4] {
        match self {
            Self::Vectord(v) => v,
            _ => [0.0; 4],
        }
    }

    #[inline]
    pub(crate) fn as_table(self) -> usize {
        match self {
            Self::Table(v) => v,
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn as_const_str(self) -> ConstStrId {
        match self {
            Self::String(id) => id,
            _ => ConstStrId::EMPTY,
        }
    }
}

impl Constant {
    #[inline]
    pub(crate) fn as_const_str(&self) -> ConstStrId {
        self.data.as_const_str()
    }

    #[inline]
    pub(crate) fn string_len(&self) -> u32 {
        self.data.as_const_str().len
    }
}

impl nux_luau_common::records::dense_hash_table::DenseDefault for Constant {
    fn dense_default() -> Self {
        Self::default()
    }
}

impl Default for Constant {
    fn default() -> Self {
        Self {
            r#type: Type::Type_Unknown,
            data: ConstantData::None,
        }
    }
}
