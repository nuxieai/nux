use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use crate::records::ast_name::AstName;
use crate::records::lexeme::Type;

const INITIAL_BUCKETS: usize = 128;

const K_RESERVED: [&str; 21] = [
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

#[inline]
fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

#[derive(Debug, Clone, Copy)]
struct NameEntry {
    offset: u32,
    len: u32,
    hash: u32,
    r#type: Type,
}

/// Safe interning table for Luau identifiers, attributes, and reserved keywords.
///
/// Stores all interned name bytes in a single contiguous `Vec<u8>` pool,
/// indexed by 4-byte [`AstName`] handles (`0` = empty sentinel, `1..=N` = entry
/// index + 1), with open-addressing quadratic probing over 32-bit FNV-1a hashes.
#[derive(Debug)]
pub struct AstNameTable {
    bytes: Vec<u8>,
    entries: Vec<NameEntry>,
    buckets: Vec<u32>,
}

impl Default for AstNameTable {
    fn default() -> Self {
        Self::new()
    }
}

impl AstNameTable {
    pub fn new() -> Self {
        let mut table = Self {
            bytes: Vec::with_capacity(256),
            entries: Vec::with_capacity(32),
            buckets: alloc::vec![0u32; INITIAL_BUCKETS],
        };

        for (index, &reserved) in K_RESERVED.iter().enumerate() {
            if let Ok(offset) = i32::try_from(index) {
                let raw_type = Type::Reserved_BEGIN.0.saturating_add(offset);
                if raw_type < Type::Reserved_END.0 {
                    table.add_static(reserved, Type(raw_type));
                }
            }
        }

        table
    }

    fn add_static(&mut self, name: &str, r#type: Type) -> AstName {
        let bytes = name.as_bytes();
        let hash = fnv1a_32(bytes);
        nux_luau_common::LUAU_ASSERT!(self.find_existing(bytes, hash).is_none());
        self.insert_new(bytes, hash, r#type).0
    }

    #[inline]
    fn entry(&self, name: AstName) -> Option<NameEntry> {
        let idx = name.raw().checked_sub(1)? as usize;
        self.entries.get(idx).copied()
    }

    #[inline]
    fn entry_bytes(&self, entry: NameEntry) -> &[u8] {
        let start = entry.offset as usize;
        let Some(end) = start.checked_add(entry.len as usize) else {
            return &[];
        };
        self.bytes.get(start..end).unwrap_or(&[])
    }

    fn find_existing(&self, bytes: &[u8], hash: u32) -> Option<(AstName, Type)> {
        let cap = self.buckets.len();
        if cap == 0 {
            return None;
        }
        let mask = cap.saturating_sub(1);
        let mut bucket = (hash as usize) & mask;

        for step in 0..cap {
            let id = *self.buckets.get(bucket)?;
            if id == 0 {
                return None;
            }
            let name = AstName::from_raw(id);
            if let Some(entry) = self.entry(name) {
                if entry.hash == hash && self.entry_bytes(entry) == bytes {
                    return Some((name, entry.r#type));
                }
            }
            bucket = bucket.wrapping_add(step.wrapping_add(1)) & mask;
        }

        None
    }

    fn ensure_bucket_capacity(&mut self, needed_entries: usize) -> bool {
        let Some(lhs) = needed_entries.checked_mul(8) else {
            return false;
        };
        let rhs = self.buckets.len().saturating_mul(5);
        if lhs <= rhs {
            return true;
        }

        let Some(new_cap) = self.buckets.len().checked_mul(2) else {
            return false;
        };
        if new_cap == 0 {
            return false;
        }

        let mut new_buckets = alloc::vec![0u32; new_cap];
        let mask = new_cap.saturating_sub(1);

        for (idx, entry) in self.entries.iter().enumerate() {
            let Some(id) = idx.checked_add(1).and_then(|n| u32::try_from(n).ok()) else {
                return false;
            };
            let mut bucket = (entry.hash as usize) & mask;
            let mut placed = false;
            for step in 0..new_cap {
                if let Some(slot) = new_buckets.get_mut(bucket) {
                    if *slot == 0 {
                        *slot = id;
                        placed = true;
                        break;
                    }
                }
                bucket = bucket.wrapping_add(step.wrapping_add(1)) & mask;
            }
            if !placed {
                return false;
            }
        }

        self.buckets = new_buckets;
        true
    }

    fn find_empty_bucket(&self, hash: u32) -> Option<usize> {
        let cap = self.buckets.len();
        if cap == 0 {
            return None;
        }
        let mask = cap.saturating_sub(1);
        let mut bucket = (hash as usize) & mask;

        for step in 0..cap {
            if *self.buckets.get(bucket)? == 0 {
                return Some(bucket);
            }
            bucket = bucket.wrapping_add(step.wrapping_add(1)) & mask;
        }

        None
    }

    fn insert_new(&mut self, bytes: &[u8], hash: u32, r#type: Type) -> (AstName, Type) {
        let Some(len) = u32::try_from(bytes.len()).ok() else {
            return (AstName::NONE, Type::Eof);
        };
        let Some(offset) = u32::try_from(self.bytes.len()).ok() else {
            return (AstName::NONE, Type::Eof);
        };
        if offset.checked_add(len).is_none() || self.bytes.len().checked_add(bytes.len()).is_none()
        {
            return (AstName::NONE, Type::Eof);
        }
        let Some(next_id_usize) = self.entries.len().checked_add(1) else {
            return (AstName::NONE, Type::Eof);
        };
        let Some(id) = u32::try_from(next_id_usize).ok() else {
            return (AstName::NONE, Type::Eof);
        };

        if !self.ensure_bucket_capacity(next_id_usize) {
            return (AstName::NONE, Type::Eof);
        }
        let Some(bucket) = self.find_empty_bucket(hash) else {
            return (AstName::NONE, Type::Eof);
        };

        self.bytes.extend_from_slice(bytes);
        self.entries.push(NameEntry {
            offset,
            len,
            hash,
            r#type,
        });
        if let Some(slot) = self.buckets.get_mut(bucket) {
            *slot = id;
        }

        (AstName::from_raw(id), r#type)
    }

    pub fn get_with_type_bytes(&self, bytes: &[u8]) -> (AstName, Type) {
        if u32::try_from(bytes.len()).is_err() {
            return (AstName::NONE, Type::Name);
        }
        let hash = fnv1a_32(bytes);
        self.find_existing(bytes, hash)
            .unwrap_or((AstName::NONE, Type::Name))
    }

    pub fn get_or_add_with_type_bytes(&mut self, bytes: &[u8]) -> (AstName, Type) {
        if u32::try_from(bytes.len()).is_err() {
            return (AstName::NONE, Type::Eof);
        }
        let hash = fnv1a_32(bytes);
        if let Some(existing) = self.find_existing(bytes, hash) {
            return existing;
        }

        let r#type = if bytes.first() == Some(&b'@') {
            Type::Attribute
        } else {
            Type::Name
        };
        self.insert_new(bytes, hash, r#type)
    }

    #[inline]
    pub fn get_bytes(&self, bytes: &[u8]) -> AstName {
        self.get_with_type_bytes(bytes).0
    }

    #[inline]
    pub fn get_str(&self, s: &str) -> AstName {
        self.get_bytes(s.as_bytes())
    }

    #[inline]
    pub fn get_or_add_bytes(&mut self, bytes: &[u8]) -> AstName {
        self.get_or_add_with_type_bytes(bytes).0
    }

    #[inline]
    pub fn get_or_add_str(&mut self, s: &str) -> AstName {
        self.get_or_add_bytes(s.as_bytes())
    }

    #[inline]
    pub fn as_bytes(&self, name: AstName) -> &[u8] {
        let Some(entry) = self.entry(name) else {
            return &[];
        };
        self.entry_bytes(entry)
    }

    #[inline]
    pub fn as_str(&self, name: AstName) -> Option<&str> {
        core::str::from_utf8(self.as_bytes(name)).ok()
    }

    #[inline]
    pub fn as_str_lossy(&self, name: AstName) -> Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes(name))
    }

    #[inline]
    pub fn eq_bytes(&self, name: AstName, bytes: &[u8]) -> bool {
        self.entry(name)
            .is_some_and(|entry| self.entry_bytes(entry) == bytes)
    }

    #[inline]
    pub fn eq_str(&self, name: AstName, s: &str) -> bool {
        self.eq_bytes(name, s.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_keywords_are_pre_populated_with_exact_types() {
        let table = AstNameTable::new();
        assert_eq!(
            (Type::Reserved_END.0 - Type::Reserved_BEGIN.0) as usize,
            K_RESERVED.len()
        );

        for (i, &kw) in K_RESERVED.iter().enumerate() {
            let expected_ty = Type(Type::Reserved_BEGIN.0 + i as i32);
            let (name, ty) = table.get_with_type_bytes(kw.as_bytes());
            assert!(!name.is_empty(), "keyword {kw} must be interned");
            assert_eq!(ty, expected_ty, "keyword {kw} type mismatch");
            assert_eq!(table.as_str(name), Some(kw));
            assert!(table.eq_str(name, kw));
            assert!(!table.eq_str(name, "other"));
        }
    }

    #[test]
    fn intern_dedup_growth_and_attribute_type_work() {
        let mut table = AstNameTable::new();
        assert!(table.get_str("foo").is_empty());

        let (foo, foo_ty) = table.get_or_add_with_type_bytes(b"foo");
        assert!(!foo.is_empty());
        assert_eq!(foo_ty, Type::Name);
        assert_eq!(table.get_str("foo"), foo);
        assert_eq!(table.get_or_add_str("foo"), foo);
        assert_eq!(table.as_bytes(foo), b"foo");

        let (attr, attr_ty) = table.get_or_add_with_type_bytes(b"@native");
        assert!(!attr.is_empty());
        assert_eq!(attr_ty, Type::Attribute);
        assert_eq!(
            table.get_with_type_bytes(b"@native"),
            (attr, Type::Attribute)
        );

        // Force multiple bucket rehashes and verify all entries stay intact.
        let mut ids = Vec::new();
        for i in 0..500u32 {
            let s = alloc::format!("ident_{i}");
            let id = table.get_or_add_str(&s);
            assert!(!id.is_empty());
            ids.push((s, id));
        }
        for (s, id) in &ids {
            assert_eq!(table.get_str(s), *id);
            assert_eq!(table.as_str(*id), Some(s.as_str()));
            assert!(table.eq_str(*id, s));
        }
        assert_eq!(table.get_str("foo"), foo);
        assert_eq!(
            table.get_str("local"),
            table.get_with_type_bytes(b"local").0
        );
    }

    #[test]
    fn empty_sentinel_non_utf8_interior_nul_and_out_of_range_are_safe() {
        let mut table = AstNameTable::new();

        // Before interning `""`, lookup returns AstName::NONE; NONE never compares equal to `""`.
        assert_eq!(table.get_with_type_bytes(b""), (AstName::NONE, Type::Name));
        assert_eq!(table.as_bytes(AstName::NONE), b"");
        assert_eq!(table.as_str(AstName::NONE), Some(""));
        assert_eq!(table.as_str_lossy(AstName::NONE), "");
        assert!(!table.eq_bytes(AstName::NONE, b""));
        assert!(!table.eq_str(AstName::NONE, ""));

        // Interning an empty string (e.g., quoted property `[""]`) yields a nonzero ID distinct
        // from AstName::NONE while AstName::NONE remains absent.
        let (empty_id, empty_ty) = table.get_or_add_with_type_bytes(b"");
        assert!(!empty_id.is_empty());
        assert_eq!(empty_ty, Type::Name);
        assert_eq!(table.get_with_type_bytes(b""), (empty_id, Type::Name));
        assert_eq!(table.get_or_add_bytes(b""), empty_id);
        assert_eq!(table.as_bytes(empty_id), b"");
        assert_eq!(table.as_str(empty_id), Some(""));
        assert!(table.eq_bytes(empty_id, b""));
        assert!(table.eq_str(empty_id, ""));
        assert!(!table.eq_bytes(AstName::NONE, b""));

        // Out-of-range AstName from another table does not panic or match empty.
        let bad = AstName::from_raw(999_999);
        assert_eq!(table.as_bytes(bad), b"");
        assert!(!table.eq_bytes(bad, b""));

        // Non-UTF-8 bytes and interior NUL bytes round-trip faithfully.
        let raw = b"a\x00\xffb";
        let id = table.get_or_add_bytes(raw);
        assert!(!id.is_empty());
        assert_eq!(table.get_bytes(raw), id);
        assert_eq!(table.as_bytes(id), raw);
        assert_eq!(table.as_str(id), None);
        assert!(table.eq_bytes(id, raw));
        assert!(!table.eq_bytes(id, b"a"));
        assert_eq!(table.as_str_lossy(id), "a\0\u{FFFD}b");
    }

    #[test]
    fn u32_entry_overflow_guard_does_not_panic_or_corrupt_table() {
        let mut table = AstNameTable::new();
        let existing = table.get_or_add_str("keep");
        // Simulate an entry table that cannot allocate another bucket/ID.
        table.buckets.clear();
        assert_eq!(
            table.get_or_add_with_type_bytes(b"overflow"),
            (AstName::NONE, Type::Eof)
        );
        assert_eq!(table.as_str(existing), Some("keep"));
    }
}
