/// Interned identifier handle owned by [`crate::records::ast_name_table::AstNameTable`].
///
/// `AstName::NONE` (`0`) is the empty/absent sentinel matching C++
/// `AstName { value: nullptr }`. All interned entries carry non-zero 1-based
/// IDs referencing byte spans in the owning `AstNameTable`.
///
/// `AstName` intentionally omits `Ord`/`PartialOrd` so interning order is never
/// silently substituted for lexicographic byte comparison; compare
/// `names.as_bytes(a).cmp(names.as_bytes(b))` explicitly when ordering is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AstName(u32);

impl AstName {
    pub const NONE: Self = Self(0);

    #[inline]
    pub const fn new() -> Self {
        Self::NONE
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub(crate) const fn from_raw(id: u32) -> Self {
        Self(id)
    }

    #[inline]
    pub(crate) const fn raw(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::AstName;

    #[test]
    fn ast_name_is_four_byte_copy_with_zero_empty_sentinel() {
        assert_eq!(core::mem::size_of::<AstName>(), 4);
        assert_eq!(AstName::default(), AstName::new());
        assert_eq!(AstName::new(), AstName::NONE);
        assert!(AstName::new().is_empty());
        assert!(!AstName::from_raw(1).is_empty());
    }
}
