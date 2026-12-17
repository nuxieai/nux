//! Typed AST arena, compact 4-byte node handles, and 8-byte arena slices.
//!
//! Replaces legacy raw-pointer bump allocations for migrated AST node families
//! (`AstAttr`, `AstLocal`, and subsequent slices) with safe, owned `Vec`-backed
//! storage carried directly on [`crate::records::parse_result::ParseResult`].
//!
//! - [`AttrId`] and [`LocalId`] are 4-byte `Copy` handles (`0` = empty
//!   sentinel, 1-based indexing into the owning [`AstArena`]).
//! - [`AstSlice<T>`] is an 8-byte `Copy`, `Drop`-free `(start, len)` span into
//!   the corresponding flat list vector on [`AstArena`].
//! - Allocation helpers are marked `#[inline(never)]` so recursive parser
//!   frames stay small on 2 MiB debug/WASM worker stacks.

use crate::records::ast_attr::AstAttr;
use crate::records::ast_local::AstLocal;
use alloc::vec::Vec;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;
use nux_luau_common::records::dense_hash_table::DenseDefault;

/// Compact 4-byte handle identifying an [`AstAttr`] inside an [`AstArena`].
///
/// `AttrId::NONE` (`0`) is the empty/absent sentinel. Valid entries use 1-based
/// indices (`1..=u32::MAX`) into [`AstArena`].
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AttrId(u32);

impl AttrId {
    pub const NONE: Self = Self(0);

    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[inline]
    pub(crate) fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        Some(Self(raw))
    }

    #[inline]
    pub(crate) fn index(self) -> Option<usize> {
        self.0.checked_sub(1).map(|idx| idx as usize)
    }
}

impl DenseDefault for AttrId {
    #[inline]
    fn dense_default() -> Self {
        Self::NONE
    }
}

/// Compact 4-byte handle identifying an [`AstLocal`] inside an [`AstArena`].
///
/// `LocalId::NONE` (`0`) is the empty/absent sentinel. Valid arena entries use
/// 1-based indices in `1..u32::MAX`. `LocalId::SYNTHETIC_EXPORT` (`u32::MAX`)
/// is reserved for the compiler's synthetic module export-table local and is
/// never allocated by [`AstArena::alloc_local`].
#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LocalId(u32);

impl LocalId {
    pub const NONE: Self = Self(0);
    pub const SYNTHETIC_EXPORT: Self = Self(u32::MAX);

    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[inline]
    pub(crate) fn from_index(index: usize) -> Option<Self> {
        let one_based = index.checked_add(1)?;
        let raw = u32::try_from(one_based).ok()?;
        if raw == u32::MAX {
            return None;
        }
        Some(Self(raw))
    }

    #[inline]
    pub(crate) fn index(self) -> Option<usize> {
        if self.0 == 0 || self.0 == u32::MAX {
            return None;
        }
        self.0.checked_sub(1).map(|idx| idx as usize)
    }
}

impl DenseDefault for LocalId {
    #[inline]
    fn dense_default() -> Self {
        Self::NONE
    }
}

/// Compact 8-byte `Copy`, `Drop`-free slice handle referencing a contiguous
/// range of `T` elements stored in [`AstArena`].
#[repr(C)]
pub struct AstSlice<T> {
    pub start: u32,
    pub len: u32,
    _marker: PhantomData<T>,
}

impl<T> AstSlice<T> {
    pub const EMPTY: Self = Self {
        start: 0,
        len: 0,
        _marker: PhantomData,
    };

    #[inline]
    pub const fn new(start: u32, len: u32) -> Self {
        Self {
            start,
            len,
            _marker: PhantomData,
        }
    }

    #[inline]
    pub const fn len(self) -> usize {
        self.len as usize
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }
}

impl<T> Clone for AstSlice<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for AstSlice<T> {}

impl<T> PartialEq for AstSlice<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && self.len == other.len
    }
}

impl<T> Eq for AstSlice<T> {}

impl<T> Hash for AstSlice<T> {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.start.hash(state);
        self.len.hash(state);
    }
}

impl<T> Default for AstSlice<T> {
    #[inline]
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T> fmt::Debug for AstSlice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AstSlice")
            .field("start", &self.start)
            .field("len", &self.len)
            .finish()
    }
}

/// Owning typed arena storing migrated AST nodes and flat handle slices.
#[derive(Debug, Clone, Default)]
pub struct AstArena {
    attrs: Vec<AstAttr>,
    attr_lists: Vec<AttrId>,
    locals: Vec<AstLocal>,
    local_lists: Vec<LocalId>,
}

impl AstArena {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline(never)]
    pub fn alloc_attr(&mut self, attr: AstAttr) -> AttrId {
        let Some(id) = AttrId::from_index(self.attrs.len()) else {
            return AttrId::NONE;
        };
        self.attrs.push(attr);
        id
    }

    #[inline(never)]
    pub fn alloc_attr_slice(&mut self, items: &[AttrId]) -> AstSlice<AttrId> {
        if items.is_empty() {
            return AstSlice::EMPTY;
        }
        let start_usize = self.attr_lists.len();
        let Some(end_usize) = start_usize.checked_add(items.len()) else {
            return AstSlice::EMPTY;
        };
        let (Ok(start), Ok(len), Ok(_end)) = (
            u32::try_from(start_usize),
            u32::try_from(items.len()),
            u32::try_from(end_usize),
        ) else {
            return AstSlice::EMPTY;
        };
        self.attr_lists.extend_from_slice(items);
        AstSlice::new(start, len)
    }

    #[inline]
    pub fn attr(&self, id: AttrId) -> Option<&AstAttr> {
        self.attrs.get(id.index()?)
    }

    #[inline]
    pub fn attr_mut(&mut self, id: AttrId) -> Option<&mut AstAttr> {
        self.attrs.get_mut(id.index()?)
    }

    #[inline]
    pub fn attrs(&self, slice: AstSlice<AttrId>) -> &[AttrId] {
        if slice.len == 0 {
            return &[];
        }
        let start = slice.start as usize;
        let Some(end) = start.checked_add(slice.len as usize) else {
            return &[];
        };
        self.attr_lists.get(start..end).unwrap_or(&[])
    }

    #[inline]
    pub fn attrs_len(&self) -> usize {
        self.attrs.len()
    }

    #[inline(never)]
    pub fn alloc_local(&mut self, local: AstLocal) -> LocalId {
        let Some(id) = LocalId::from_index(self.locals.len()) else {
            return LocalId::NONE;
        };
        self.locals.push(local);
        id
    }

    #[inline(never)]
    pub fn alloc_local_slice(&mut self, items: &[LocalId]) -> AstSlice<LocalId> {
        if items.is_empty() {
            return AstSlice::EMPTY;
        }
        let start_usize = self.local_lists.len();
        let Some(end_usize) = start_usize.checked_add(items.len()) else {
            return AstSlice::EMPTY;
        };
        let (Ok(start), Ok(len), Ok(_end)) = (
            u32::try_from(start_usize),
            u32::try_from(items.len()),
            u32::try_from(end_usize),
        ) else {
            return AstSlice::EMPTY;
        };
        self.local_lists.extend_from_slice(items);
        AstSlice::new(start, len)
    }

    #[inline]
    pub fn local(&self, id: LocalId) -> Option<&AstLocal> {
        self.locals.get(id.index()?)
    }

    #[inline]
    pub fn local_mut(&mut self, id: LocalId) -> Option<&mut AstLocal> {
        self.locals.get_mut(id.index()?)
    }

    #[inline]
    pub fn locals(&self, slice: AstSlice<LocalId>) -> &[LocalId] {
        if slice.len == 0 {
            return &[];
        }
        let start = slice.start as usize;
        let Some(end) = start.checked_add(slice.len as usize) else {
            return &[];
        };
        self.local_lists.get(start..end).unwrap_or(&[])
    }

    #[inline]
    pub fn locals_len(&self) -> usize {
        self.locals.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::ast_array::AstArray;
    use crate::records::ast_attr::AstAttrType;
    use crate::records::ast_name::AstName;
    use crate::records::location::Location;
    use nux_luau_common::records::dense_hash_map::DenseHashMap;

    #[test]
    fn arena_handle_and_slice_sizes_and_sentinels() {
        assert_eq!(core::mem::size_of::<AttrId>(), 4);
        assert_eq!(core::mem::size_of::<LocalId>(), 4);
        assert_eq!(core::mem::size_of::<AstSlice<AttrId>>(), 8);
        assert_eq!(core::mem::size_of::<AstSlice<LocalId>>(), 8);

        assert!(AttrId::NONE.is_none());
        assert!(!AttrId::NONE.is_some());
        assert_eq!(AttrId::default(), AttrId::NONE);
        assert_eq!(AttrId::dense_default(), AttrId::NONE);
        assert_eq!(AttrId::NONE.index(), None);

        assert!(LocalId::NONE.is_none());
        assert!(!LocalId::NONE.is_some());
        assert_eq!(LocalId::default(), LocalId::NONE);
        assert_eq!(LocalId::dense_default(), LocalId::NONE);
        assert_eq!(LocalId::NONE.index(), None);
        assert!(LocalId::SYNTHETIC_EXPORT.is_some());
        assert_eq!(LocalId::SYNTHETIC_EXPORT.index(), None);
        assert_eq!(LocalId::from_index((u32::MAX - 1) as usize), None);
        assert_eq!(AttrId::from_index(u32::MAX as usize), None);
    }

    #[test]
    fn arena_alloc_lookup_slice_and_dense_hash_map_roundtrip() {
        let mut arena = AstArena::new();
        assert!(arena.attr(AttrId::NONE).is_none());
        assert!(arena.local(LocalId::NONE).is_none());
        assert!(arena.local(LocalId::SYNTHETIC_EXPORT).is_none());
        assert!(arena.attrs(AstSlice::EMPTY).is_empty());
        assert!(arena.locals(AstSlice::EMPTY).is_empty());
        // Out-of-bounds or overflowing slices return empty without panicking.
        assert!(arena.attrs(AstSlice::new(u32::MAX, u32::MAX)).is_empty());
        assert!(arena.locals(AstSlice::new(100, 5)).is_empty());

        let a1 = arena.alloc_attr(
            AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                Location::default(),
                AstAttrType::Native,
                AstArray::default(),
                AstName::NONE,
            ),
        );
        let a2 = arena.alloc_attr(
            AstAttr::ast_attr_location_type_item_ast_array_ast_expr_ast_name(
                Location::default(),
                AstAttrType::Checked,
                AstArray::default(),
                AstName::NONE,
            ),
        );
        assert!(a1.is_some());
        assert!(a2.is_some());
        assert_ne!(a1, a2);
        assert_eq!(arena.attr(a1).map(|a| a.r#type), Some(AstAttrType::Native));
        assert_eq!(arena.attr(a2).map(|a| a.r#type), Some(AstAttrType::Checked));
        assert_eq!(arena.attrs_len(), 2);

        let attr_slice = arena.alloc_attr_slice(&[a1, a2]);
        assert_eq!(attr_slice.len(), 2);
        assert!(!attr_slice.is_empty());
        assert_eq!(arena.attrs(attr_slice), &[a1, a2]);

        let l1 = arena.alloc_local(AstLocal::new(
            AstName::NONE,
            Location::default(),
            LocalId::NONE,
            0,
            0,
            core::ptr::null_mut(),
            false,
        ));
        let l2 = arena.alloc_local(AstLocal::new(
            AstName::NONE,
            Location::default(),
            l1,
            1,
            2,
            core::ptr::null_mut(),
            true,
        ));
        assert!(l1.is_some());
        assert!(l2.is_some());
        assert_eq!(arena.local(l2).map(|l| l.shadow), Some(l1));
        assert_eq!(arena.locals_len(), 2);

        if let Some(local) = arena.local_mut(l1) {
            local.is_exported = true;
        }
        assert_eq!(arena.local(l1).map(|l| l.is_exported), Some(true));

        let local_slice = arena.alloc_local_slice(&[l1, l2]);
        assert_eq!(local_slice.len(), 2);
        assert_eq!(arena.locals(local_slice), &[l1, l2]);

        let mut map: DenseHashMap<LocalId, u32> = DenseHashMap::new(LocalId::NONE);
        map.set(l1, 10);
        map.set(l2, 20);
        map.set(LocalId::SYNTHETIC_EXPORT, 99);
        assert_eq!(map.find(&l1), Some(&10));
        assert_eq!(map.find(&l2), Some(&20));
        assert_eq!(map.find(&LocalId::SYNTHETIC_EXPORT), Some(&99));
    }
}
