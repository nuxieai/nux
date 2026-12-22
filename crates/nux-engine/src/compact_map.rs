//! Minimal monomorphization-collapsed ordered and hash maps/sets backed by
//! shared concrete key indexes (`BTreeMap<u64, u32>`, `HashMap<u64, u32>`,
//! `HashMap<u64, u32, FastBuildHasher>`, and `HashMap<String, u32>`).
//!
//! Sharing these concrete index tables lets LTO deduplicate all `BTreeMap` and
//! `hashbrown::RawTable` machinery across the workspace with zero `unsafe`
//! code, pointer-sized inline footprint when empty, and preserved O(log N) /
//! O(1) operations.

use std::collections::{BTreeMap, HashMap, btree_map, hash_map};
use std::marker::PhantomData;

use crate::id::{
    BoneId, BoxId, DragId, FastBuildHasher, FilterId, Model3dId, NodeIdx, Scene3dId, ScriptId,
    ScrollId, SemanticId, ShaderId, SkinId, VideoId,
};

#[derive(Debug, Default)]
struct U64KeyIndex(BTreeMap<u64, u32>);

impl U64KeyIndex {
    #[inline]
    const fn new() -> Self {
        Self(BTreeMap::new())
    }

    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline(never)]
    fn clear(&mut self) {
        self.0.clear();
    }

    #[inline(never)]
    fn get(&self, key: u64) -> Option<u32> {
        self.0.get(&key).copied()
    }

    #[inline(never)]
    fn remove(&mut self, key: u64) -> Option<u32> {
        self.0.remove_entry(&key).map(|(_, slot)| slot)
    }

    #[inline(never)]
    fn reserve_slot(&mut self, key: u64, candidate_slot: u32) -> Result<u32, u32> {
        match self.0.entry(key) {
            btree_map::Entry::Occupied(occupied) => Ok(*occupied.get()),
            btree_map::Entry::Vacant(vacant) => {
                vacant.insert(candidate_slot);
                Err(candidate_slot)
            }
        }
    }

    #[inline(never)]
    fn retain_dyn(&mut self, keep: &mut dyn FnMut(u64, u32) -> bool) {
        self.0.retain(|&k, &mut slot| keep(k, slot));
    }

    #[inline]
    fn keys(&self) -> btree_map::Keys<'_, u64, u32> {
        self.0.keys()
    }
}

impl Clone for U64KeyIndex {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[inline(never)]
fn peek_next_slot_idx(free: &[u32], slots_len: usize) -> Option<u32> {
    if let Some(&slot) = free.last() {
        Some(slot)
    } else {
        u32::try_from(slots_len).ok()
    }
}

#[derive(Debug)]
struct CompactU64MapInner<V> {
    index: U64KeyIndex,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<V> CompactU64MapInner<V> {
    #[inline]
    const fn new() -> Self {
        Self {
            index: U64KeyIndex::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }
}

/// Ordered `u64`-keyed map with lazily boxed backing state (`size_of::<usize>()`
/// inline footprint, zero heap allocation while empty).
#[derive(Debug)]
pub(crate) struct CompactU64Map<V> {
    inner: Option<Box<CompactU64MapInner<V>>>,
}

impl<V> Default for CompactU64Map<V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Clone> Clone for CompactU64Map<V> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.index.is_empty() => Self {
                inner: Some(Box::new(CompactU64MapInner {
                    index: inner.index.clone(),
                    slots: inner.slots.clone(),
                    free: inner.free.clone(),
                })),
            },
            _ => Self::new(),
        }
    }
}

impl<V> CompactU64Map<V> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut CompactU64MapInner<V> {
        self.inner
            .get_or_insert_with(|| Box::new(CompactU64MapInner::new()))
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, |inner| inner.index.len())
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.inner
            .as_deref()
            .is_none_or(|inner| inner.index.is_empty())
    }

    pub(crate) fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.index.clear();
            inner.slots.clear();
            inner.free.clear();
        }
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: &u64) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.index.get(*key).is_some())
    }

    #[inline]
    pub(crate) fn get(&self, key: &u64) -> Option<&V> {
        let inner = self.inner.as_deref()?;
        let slot = inner.index.get(*key)?;
        let idx = usize::try_from(slot).ok()?;
        inner.slots.get(idx)?.as_ref()
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, key: &u64) -> Option<&mut V> {
        let inner = self.inner.as_deref_mut()?;
        let slot = inner.index.get(*key)?;
        let idx = usize::try_from(slot).ok()?;
        inner.slots.get_mut(idx)?.as_mut()
    }

    pub(crate) fn insert(&mut self, key: u64, value: V) -> Option<V> {
        let inner = self.alloc_inner();
        if let Some(candidate) = peek_next_slot_idx(&inner.free, inner.slots.len()) {
            match inner.index.reserve_slot(key, candidate) {
                Ok(existing) => {
                    let idx = usize::try_from(existing).ok()?;
                    inner.slots.get_mut(idx)?.replace(value)
                }
                Err(slot) => {
                    if let Some(reused) = inner.free.pop() {
                        debug_assert_eq!(reused, slot);
                        if let Some(cell) = usize::try_from(reused)
                            .ok()
                            .and_then(|idx| inner.slots.get_mut(idx))
                        {
                            *cell = Some(value);
                        }
                    } else {
                        inner.slots.push(Some(value));
                    }
                    None
                }
            }
        } else if let Some(existing) = inner.index.get(key) {
            let idx = usize::try_from(existing).ok()?;
            inner.slots.get_mut(idx)?.replace(value)
        } else {
            None
        }
    }

    pub(crate) fn remove(&mut self, key: &u64) -> Option<V> {
        let inner = self.inner.as_deref_mut()?;
        let slot = inner.index.remove(*key)?;
        let idx = usize::try_from(slot).ok()?;
        let val = inner.slots.get_mut(idx)?.take();
        inner.free.push(slot);
        val
    }

    pub(crate) fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&u64, &mut V) -> bool,
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        let free = &mut inner.free;
        inner.index.retain_dyn(&mut |key, slot| {
            let Some(idx) = usize::try_from(slot).ok() else {
                return false;
            };
            let Some(cell) = slots.get_mut(idx) else {
                return false;
            };
            let Some(val) = cell.as_mut() else {
                return false;
            };
            if f(&key, val) {
                true
            } else {
                *cell = None;
                free.push(slot);
                false
            }
        });
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CompactU64Set {
    index: U64KeyIndex,
}

impl CompactU64Set {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            index: U64KeyIndex::new(),
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.index.len()
    }

    #[inline]
    pub(crate) fn insert(&mut self, key: u64) -> bool {
        self.index.reserve_slot(key, 0).is_err()
    }

    #[inline]
    pub(crate) fn iter(&self) -> std::iter::Copied<btree_map::Keys<'_, u64, u32>> {
        self.index.keys().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_u64_map_is_pointer_sized_and_reuses_freed_slots() {
        assert_eq!(
            std::mem::size_of::<CompactU64Map<String>>(),
            std::mem::size_of::<usize>()
        );
        let mut map = CompactU64Map::new();
        assert!(map.is_empty());
        assert_eq!(map.insert(10, "a".to_owned()), None);
        assert_eq!(map.insert(20, "b".to_owned()), None);
        assert_eq!(map.remove(&10), Some("a".to_owned()));
        assert_eq!(map.remove(&20), Some("b".to_owned()));
        assert!(map.is_empty());
        assert_eq!(map.insert(30, "c".to_owned()), None);
        assert_eq!(map.get(&30).map(String::as_str), Some("c"));
        let cloned = map.clone();
        assert_eq!(cloned.get(&30).map(String::as_str), Some("c"));
        map.clear();
        assert!(map.is_empty());
        assert!(map.clone().is_empty());
    }

    #[test]
    fn compact_hash_maps_are_pointer_sized_and_roundtrip() {
        assert_eq!(
            std::mem::size_of::<CompactU64U32Map<NodeIdx, FilterId>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactU64HashMap<NodeIdx, String>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactU64HashSet<NodeIdx>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactStringU32Map<u32>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactStringHashMap<String>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactStringHashSet>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactFastU64U32Map<NodeIdx, ShaderId>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactFastU64HashMap<NodeIdx, Vec<u32>>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<CompactFastU64HashSet<NodeIdx>>(),
            std::mem::size_of::<usize>()
        );

        let mut u32_map: CompactU64U32Map<NodeIdx, FilterId> = CompactU64U32Map::new();
        assert!(u32_map.is_empty());
        assert_eq!(u32_map.insert(NodeIdx(3), FilterId(7)), None);
        assert_eq!(u32_map.insert(NodeIdx(3), FilterId(9)), Some(FilterId(7)));
        assert_eq!(u32_map.get(&NodeIdx(3)), Some(FilterId(9)));
        assert_eq!(u32_map.remove(&NodeIdx(3)), Some(FilterId(9)));
        assert!(u32_map.is_empty());

        let mut map: CompactU64HashMap<(i32, ScriptId), (f32, f32)> = CompactU64HashMap::new();
        let k1 = (-5, ScriptId(42));
        let k2 = (12, ScriptId(99));
        assert_eq!(map.insert(k1, (1.0, 2.0)), None);
        assert_eq!(map.insert(k2, (3.0, 4.0)), None);
        assert_eq!(map.get(&k1), Some(&(1.0, 2.0)));
        assert_eq!(map.remove(&k1), Some((1.0, 2.0)));
        let slot = map.get_or_insert_with(k1, || (5.0, 6.0));
        assert_eq!(slot, Some(&mut (5.0, 6.0)));
        map.retain(|k, _| k == k1);
        assert_eq!(map.len(), 1);
        assert_eq!(map.get(&k2), None);

        let mut smap: CompactStringHashMap<u64> = CompactStringHashMap::new();
        assert_eq!(smap.insert("alpha".to_owned(), 10), None);
        assert_eq!(smap.insert("beta".to_owned(), 20), None);
        assert_eq!(smap.get("alpha"), Some(&10));
        assert_eq!(smap.remove("alpha"), Some(10));
        assert_eq!(
            smap.get_or_insert_with("gamma".to_owned(), || 30),
            Some(&mut 30)
        );
        smap.retain(|k, _| k == "gamma");
        assert_eq!(smap.len(), 1);
        assert_eq!(smap.get("gamma"), Some(&30));

        let mut sset = CompactStringHashSet::new();
        assert!(sset.insert("a".to_owned()));
        assert!(!sset.insert("a".to_owned()));
        assert!(sset.contains("a"));
        assert!(sset.remove("a"));
        assert!(!sset.contains("a"));
    }
}

// =========================================================================
// Monomorphization-collapsed hash maps and sets
// =========================================================================

pub(crate) trait CompactU64Key: Copy {
    fn to_u64(self) -> u64;
    fn from_u64(raw: u64) -> Self;
}

impl CompactU64Key for u64 {
    #[inline]
    fn to_u64(self) -> u64 {
        self
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        raw
    }
}

impl CompactU64Key for u32 {
    #[inline]
    fn to_u64(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        raw as u32
    }
}

impl CompactU64Key for u16 {
    #[inline]
    fn to_u64(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        raw as u16
    }
}

impl CompactU64Key for u8 {
    #[inline]
    fn to_u64(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        raw as u8
    }
}

impl CompactU64Key for i32 {
    #[inline]
    fn to_u64(self) -> u64 {
        u64::from(self as u32)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        (raw as u32) as i32
    }
}

impl CompactU64Key for usize {
    #[inline]
    fn to_u64(self) -> u64 {
        self as u64
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        raw as usize
    }
}

macro_rules! impl_compact_u32_id {
    ($($ty:ty),* $(,)?) => {
        $(
            impl CompactU64Key for $ty {
                #[inline]
                fn to_u64(self) -> u64 {
                    u64::from(self.0)
                }
                #[inline]
                fn from_u64(raw: u64) -> Self {
                    Self(raw as u32)
                }
            }

            impl CompactU32Val for $ty {
                #[inline]
                fn to_u32(self) -> u32 {
                    self.0
                }
                #[inline]
                fn from_u32(raw: u32) -> Self {
                    Self(raw)
                }
            }
        )*
    };
}

pub(crate) trait CompactU32Val: Copy {
    fn to_u32(self) -> u32;
    fn from_u32(raw: u32) -> Self;
}

impl CompactU32Val for u32 {
    #[inline]
    fn to_u32(self) -> u32 {
        self
    }
    #[inline]
    fn from_u32(raw: u32) -> Self {
        raw
    }
}

impl CompactU32Val for f32 {
    #[inline]
    fn to_u32(self) -> u32 {
        self.to_bits()
    }
    #[inline]
    fn from_u32(raw: u32) -> Self {
        Self::from_bits(raw)
    }
}

impl_compact_u32_id!(
    NodeIdx, BoxId, FilterId, ScrollId, DragId, SemanticId, BoneId, SkinId, VideoId, ScriptId,
    ShaderId, Model3dId, Scene3dId,
);

impl CompactU64Key for (u32, u32) {
    #[inline]
    fn to_u64(self) -> u64 {
        (u64::from(self.0) << 32) | u64::from(self.1)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        ((raw >> 32) as u32, raw as u32)
    }
}

impl CompactU64Key for (i32, ScriptId) {
    #[inline]
    fn to_u64(self) -> u64 {
        (u64::from(self.0 as u32) << 32) | u64::from(self.1.0)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        (((raw >> 32) as u32) as i32, ScriptId(raw as u32))
    }
}

impl CompactU64Key for (i32, Scene3dId) {
    #[inline]
    fn to_u64(self) -> u64 {
        (u64::from(self.0 as u32) << 32) | u64::from(self.1.0)
    }
    #[inline]
    fn from_u64(raw: u64) -> Self {
        (((raw >> 32) as u32) as i32, Scene3dId(raw as u32))
    }
}

#[derive(Clone, Copy)]
enum SlotTarget {
    Existing(usize),
    Reuse(usize),
    Push,
}

struct U64KeysIter<'a>(Option<hash_map::Keys<'a, u64, u32>>);

impl Iterator for U64KeysIter<'_> {
    type Item = u64;

    #[inline]
    fn next(&mut self) -> Option<u64> {
        self.0.as_mut()?.next().copied()
    }
}

struct U64U32Iter<'a>(Option<hash_map::Iter<'a, u64, u32>>);

impl Iterator for U64U32Iter<'_> {
    type Item = (u64, u32);

    #[inline]
    fn next(&mut self) -> Option<(u64, u32)> {
        self.0.as_mut()?.next().map(|(&k, &v)| (k, v))
    }
}

struct U64ValuesIter<'a>(Option<hash_map::Values<'a, u64, u32>>);

impl Iterator for U64ValuesIter<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
        self.0.as_mut()?.next().copied()
    }
}

struct U64MapIter<'a, V> {
    index: Option<hash_map::Iter<'a, u64, u32>>,
    slots: &'a [Option<V>],
}

impl<'a, V> Iterator for U64MapIter<'a, V> {
    type Item = (u64, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.index.as_mut()?;
        for (&k, &slot) in iter.by_ref() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get(idx))
                .and_then(Option::as_ref)
            {
                return Some((k, v));
            }
        }
        None
    }
}

struct StringKeysIter<'a>(Option<hash_map::Keys<'a, String, u32>>);

impl<'a> Iterator for StringKeysIter<'a> {
    type Item = &'a String;

    #[inline]
    fn next(&mut self) -> Option<&'a String> {
        self.0.as_mut()?.next()
    }
}

struct StringU32Iter<'a>(Option<hash_map::Iter<'a, String, u32>>);

impl<'a> Iterator for StringU32Iter<'a> {
    type Item = (&'a String, u32);

    #[inline]
    fn next(&mut self) -> Option<(&'a String, u32)> {
        self.0.as_mut()?.next().map(|(k, &v)| (k, v))
    }
}

struct StringMapIter<'a, V> {
    index: Option<hash_map::Iter<'a, String, u32>>,
    slots: &'a [Option<V>],
}

impl<'a, V> Iterator for StringMapIter<'a, V> {
    type Item = (&'a String, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.index.as_mut()?;
        for (k, &slot) in iter.by_ref() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get(idx))
                .and_then(Option::as_ref)
            {
                return Some((k, v));
            }
        }
        None
    }
}

macro_rules! define_u64_hash_family {
    (
        index: $index_name:ident,
        map_type: $hash_map_ty:ty,
        new_map: $new_map:expr,
        u32_map: $u32_map:ident,
        raw_inner: $raw_inner:ident,
        raw_map: $raw_map:ident,
        map: $map:ident,
        set: $set:ident
    ) => {
        #[derive(Debug, Default)]
        struct $index_name($hash_map_ty);

        impl $index_name {
            #[inline]
            fn new() -> Self {
                Self($new_map)
            }

            #[inline]
            fn len(&self) -> usize {
                self.0.len()
            }

            #[inline]
            fn is_empty(&self) -> bool {
                self.0.is_empty()
            }

            #[inline(never)]
            fn clear(&mut self) {
                self.0.clear();
            }

            #[inline(never)]
            fn reserve(&mut self, additional: usize) {
                self.0.reserve(additional);
            }

            #[inline(never)]
            fn get(&self, key: u64) -> Option<u32> {
                self.0.get(&key).copied()
            }

            #[inline(never)]
            fn insert(&mut self, key: u64, val: u32) -> Option<u32> {
                self.0.insert(key, val)
            }

            #[inline(never)]
            fn remove(&mut self, key: u64) -> Option<u32> {
                self.0.remove(&key)
            }

            #[inline(never)]
            fn get_slot(&self, key: u64) -> Option<usize> {
                usize::try_from(*self.0.get(&key)?).ok()
            }

            #[inline(never)]
            fn allocate_slot(
                &mut self,
                free: &mut Vec<u32>,
                slots_len: usize,
                key: u64,
            ) -> Option<SlotTarget> {
                match self.0.entry(key) {
                    hash_map::Entry::Occupied(occupied) => usize::try_from(*occupied.get())
                        .ok()
                        .map(SlotTarget::Existing),
                    hash_map::Entry::Vacant(vacant) => {
                        if let Some(reused) = free.pop() {
                            if let Ok(idx) = usize::try_from(reused) {
                                vacant.insert(reused);
                                Some(SlotTarget::Reuse(idx))
                            } else {
                                None
                            }
                        } else {
                            let slot = u32::try_from(slots_len).ok()?;
                            vacant.insert(slot);
                            Some(SlotTarget::Push)
                        }
                    }
                }
            }

            #[inline(never)]
            fn release_slot(&mut self, free: &mut Vec<u32>, key: u64) -> Option<usize> {
                let slot = self.0.remove(&key)?;
                let idx = usize::try_from(slot).ok()?;
                free.push(slot);
                Some(idx)
            }

            #[inline(never)]
            fn reserve_slot(&mut self, key: u64, candidate_slot: u32) -> Result<u32, u32> {
                match self.0.entry(key) {
                    hash_map::Entry::Occupied(occupied) => Ok(*occupied.get()),
                    hash_map::Entry::Vacant(vacant) => {
                        vacant.insert(candidate_slot);
                        Err(candidate_slot)
                    }
                }
            }

            #[inline(never)]
            fn retain_dyn(&mut self, keep: &mut dyn FnMut(u64, &mut u32) -> bool) {
                self.0.retain(|&k, slot| keep(k, slot));
            }

            #[inline(never)]
            fn for_each_dyn(&self, f: &mut dyn FnMut(u64, u32)) {
                for (&k, &slot) in &self.0 {
                    f(k, slot);
                }
            }

            #[inline]
            fn iter(&self) -> hash_map::Iter<'_, u64, u32> {
                self.0.iter()
            }

            #[inline]
            fn keys(&self) -> hash_map::Keys<'_, u64, u32> {
                self.0.keys()
            }

            #[inline]
            fn values(&self) -> hash_map::Values<'_, u64, u32> {
                self.0.values()
            }

            #[inline]
            fn drain(&mut self) -> hash_map::Drain<'_, u64, u32> {
                self.0.drain()
            }
        }

        impl Clone for $index_name {
            #[inline(never)]
            fn clone(&self) -> Self {
                Self(self.0.clone())
            }
        }

        #[derive(Debug)]
        pub(crate) struct $u32_map<K, V> {
            inner: Option<Box<$index_name>>,
            _marker: PhantomData<(K, V)>,
        }

        impl<K, V> Default for $u32_map<K, V> {
            #[inline]
            fn default() -> Self {
                Self::new()
            }
        }

        impl<K, V> Clone for $u32_map<K, V> {
            fn clone(&self) -> Self {
                match self.inner.as_deref() {
                    Some(inner) if !inner.is_empty() => Self {
                        inner: Some(Box::new(inner.clone())),
                        _marker: PhantomData,
                    },
                    _ => Self::new(),
                }
            }
        }

        #[allow(dead_code)]
        impl<K, V> $u32_map<K, V> {
            #[inline]
            pub(crate) const fn new() -> Self {
                Self {
                    inner: None,
                    _marker: PhantomData,
                }
            }
        }

        #[allow(dead_code)]
        impl<K: CompactU64Key, V: CompactU32Val> $u32_map<K, V> {
            #[inline(never)]
            fn alloc_inner(&mut self) -> &mut $index_name {
                self.inner
                    .get_or_insert_with(|| Box::new($index_name::new()))
            }

            #[inline]
            pub(crate) fn len(&self) -> usize {
                self.inner.as_deref().map_or(0, $index_name::len)
            }

            #[inline]
            pub(crate) fn is_empty(&self) -> bool {
                self.inner.as_deref().is_none_or($index_name::is_empty)
            }

            #[inline]
            pub(crate) fn clear(&mut self) {
                if let Some(inner) = self.inner.as_deref_mut() {
                    inner.clear();
                }
            }

            #[inline]
            pub(crate) fn contains_key(&self, key: &K) -> bool {
                self.inner
                    .as_deref()
                    .is_some_and(|inner| inner.get(key.to_u64()).is_some())
            }

            #[inline]
            pub(crate) fn get(&self, key: &K) -> Option<V> {
                let raw = self.inner.as_deref()?.get(key.to_u64())?;
                Some(V::from_u32(raw))
            }

            #[inline]
            pub(crate) fn insert(&mut self, key: K, val: V) -> Option<V> {
                self.alloc_inner()
                    .insert(key.to_u64(), val.to_u32())
                    .map(V::from_u32)
            }

            #[inline]
            pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
                self.inner
                    .as_deref_mut()?
                    .remove(key.to_u64())
                    .map(V::from_u32)
            }

            pub(crate) fn retain<F>(&mut self, mut f: F)
            where
                F: FnMut(K, &mut V) -> bool,
            {
                let Some(inner) = self.inner.as_deref_mut() else {
                    return;
                };
                inner.retain_dyn(&mut |raw_k, raw_v| {
                    let mut val = V::from_u32(*raw_v);
                    let keep = f(K::from_u64(raw_k), &mut val);
                    if keep {
                        *raw_v = val.to_u32();
                    }
                    keep
                });
            }

            #[inline]
            pub(crate) fn iter(&self) -> impl Iterator<Item = (K, V)> + '_ {
                U64U32Iter(self.inner.as_deref().map($index_name::iter))
                    .map(|(k, v)| (K::from_u64(k), V::from_u32(v)))
            }

            #[inline]
            pub(crate) fn keys(&self) -> impl Iterator<Item = K> + '_ {
                U64KeysIter(self.inner.as_deref().map($index_name::keys)).map(K::from_u64)
            }

            #[inline]
            pub(crate) fn values(&self) -> impl Iterator<Item = V> + '_ {
                U64ValuesIter(self.inner.as_deref().map($index_name::values)).map(V::from_u32)
            }
        }

        #[derive(Debug)]
        struct $raw_inner<V> {
            index: $index_name,
            slots: Vec<Option<V>>,
            free: Vec<u32>,
        }

        impl<V> $raw_inner<V> {
            #[inline]
            fn new() -> Self {
                Self {
                    index: $index_name::new(),
                    slots: Vec::new(),
                    free: Vec::new(),
                }
            }
        }

        #[derive(Debug)]
        struct $raw_map<V> {
            inner: Option<Box<$raw_inner<V>>>,
        }

        impl<V> Default for $raw_map<V> {
            #[inline]
            fn default() -> Self {
                Self::new()
            }
        }

        impl<V: Clone> Clone for $raw_map<V> {
            fn clone(&self) -> Self {
                match self.inner.as_deref() {
                    Some(inner) if !inner.index.is_empty() => Self {
                        inner: Some(Box::new($raw_inner {
                            index: inner.index.clone(),
                            slots: inner.slots.clone(),
                            free: inner.free.clone(),
                        })),
                    },
                    _ => Self::new(),
                }
            }
        }

        #[allow(dead_code)]
        impl<V> $raw_map<V> {
            #[inline]
            const fn new() -> Self {
                Self { inner: None }
            }

            #[inline(never)]
            fn alloc_inner(&mut self) -> &mut $raw_inner<V> {
                self.inner
                    .get_or_insert_with(|| Box::new($raw_inner::new()))
            }

            #[inline]
            fn len(&self) -> usize {
                self.inner.as_deref().map_or(0, |inner| inner.index.len())
            }

            #[inline]
            fn is_empty(&self) -> bool {
                self.inner
                    .as_deref()
                    .is_none_or(|inner| inner.index.is_empty())
            }

            fn clear(&mut self) {
                if let Some(inner) = self.inner.as_deref_mut() {
                    inner.index.clear();
                    inner.slots.clear();
                    inner.free.clear();
                }
            }

            fn reserve(&mut self, additional: usize) {
                if additional == 0 {
                    return;
                }
                let inner = self.alloc_inner();
                inner.index.reserve(additional);
                inner.slots.reserve(additional);
            }

            #[inline]
            fn contains_key(&self, key: u64) -> bool {
                self.inner
                    .as_deref()
                    .is_some_and(|inner| inner.index.get(key).is_some())
            }

            #[inline]
            fn get(&self, key: u64) -> Option<&V> {
                let inner = self.inner.as_deref()?;
                let idx = inner.index.get_slot(key)?;
                inner.slots.get(idx)?.as_ref()
            }

            #[inline]
            fn get_mut(&mut self, key: u64) -> Option<&mut V> {
                let inner = self.inner.as_deref_mut()?;
                let idx = inner.index.get_slot(key)?;
                inner.slots.get_mut(idx)?.as_mut()
            }

            fn insert(&mut self, key: u64, value: V) -> Option<V> {
                let inner = self.alloc_inner();
                match inner
                    .index
                    .allocate_slot(&mut inner.free, inner.slots.len(), key)?
                {
                    SlotTarget::Existing(idx) | SlotTarget::Reuse(idx) => {
                        inner.slots.get_mut(idx)?.replace(value)
                    }
                    SlotTarget::Push => {
                        inner.slots.push(Some(value));
                        None
                    }
                }
            }

            fn insert_at(&mut self, key: u64, value: V) -> Option<&mut V> {
                let inner = self.alloc_inner();
                match inner
                    .index
                    .allocate_slot(&mut inner.free, inner.slots.len(), key)?
                {
                    SlotTarget::Existing(idx) => inner.slots.get_mut(idx)?.as_mut(),
                    SlotTarget::Reuse(idx) => Some(inner.slots.get_mut(idx)?.insert(value)),
                    SlotTarget::Push => {
                        inner.slots.push(Some(value));
                        inner.slots.last_mut()?.as_mut()
                    }
                }
            }

            #[inline]
            fn get_or_insert_with<F: FnOnce() -> V>(
                &mut self,
                key: u64,
                make: F,
            ) -> Option<&mut V> {
                if let Some(idx) = self.inner.as_deref().and_then(|i| i.index.get_slot(key)) {
                    return self.inner.as_deref_mut()?.slots.get_mut(idx)?.as_mut();
                }
                self.insert_at(key, make())
            }

            fn remove(&mut self, key: u64) -> Option<V> {
                let inner = self.inner.as_deref_mut()?;
                let idx = inner.index.release_slot(&mut inner.free, key)?;
                inner.slots.get_mut(idx)?.take()
            }

            fn retain<F>(&mut self, mut f: F)
            where
                F: FnMut(u64, &mut V) -> bool,
            {
                let Some(inner) = self.inner.as_deref_mut() else {
                    return;
                };
                let slots = &mut inner.slots;
                let free = &mut inner.free;
                inner.index.retain_dyn(&mut |key, slot| {
                    let slot_idx = *slot;
                    let Some(idx) = usize::try_from(slot_idx).ok() else {
                        return false;
                    };
                    let Some(cell) = slots.get_mut(idx) else {
                        return false;
                    };
                    let Some(val) = cell.as_mut() else {
                        return false;
                    };
                    if f(key, val) {
                        true
                    } else {
                        *cell = None;
                        free.push(slot_idx);
                        false
                    }
                });
            }

            fn for_each_mut<F>(&mut self, mut f: F)
            where
                F: FnMut(u64, &mut V),
            {
                let Some(inner) = self.inner.as_deref_mut() else {
                    return;
                };
                let slots = &mut inner.slots;
                inner.index.for_each_dyn(&mut |key, slot| {
                    if let Some(val) = usize::try_from(slot)
                        .ok()
                        .and_then(|idx| slots.get_mut(idx))
                        .and_then(Option::as_mut)
                    {
                        f(key, val);
                    }
                });
            }

            #[inline]
            fn iter(&self) -> U64MapIter<'_, V> {
                match self.inner.as_deref() {
                    Some(inner) => U64MapIter {
                        index: Some(inner.index.iter()),
                        slots: &inner.slots,
                    },
                    None => U64MapIter {
                        index: None,
                        slots: &[],
                    },
                }
            }

            #[inline]
            fn keys(&self) -> U64KeysIter<'_> {
                U64KeysIter(self.inner.as_deref().map(|inner| inner.index.keys()))
            }

            #[inline]
            fn values(&self) -> std::iter::Flatten<std::slice::Iter<'_, Option<V>>> {
                self.inner
                    .as_deref()
                    .map_or(&[][..], |inner| inner.slots.as_slice())
                    .iter()
                    .flatten()
            }

            fn drain(&mut self) -> Vec<(u64, V)> {
                let Some(inner) = self.inner.as_deref_mut() else {
                    return Vec::new();
                };
                let mut out = Vec::with_capacity(inner.index.len());
                for (k, slot) in inner.index.drain() {
                    if let Some(v) = usize::try_from(slot)
                        .ok()
                        .and_then(|idx| inner.slots.get_mut(idx))
                        .and_then(Option::take)
                    {
                        out.push((k, v));
                    }
                }
                inner.slots.clear();
                inner.free.clear();
                out
            }
        }

        #[derive(Debug)]
        pub(crate) struct $map<K, V> {
            raw: $raw_map<V>,
            _key: PhantomData<K>,
        }

        impl<K, V> Default for $map<K, V> {
            #[inline]
            fn default() -> Self {
                Self::new()
            }
        }

        impl<K, V: Clone> Clone for $map<K, V> {
            #[inline]
            fn clone(&self) -> Self {
                Self {
                    raw: self.raw.clone(),
                    _key: PhantomData,
                }
            }
        }

        #[allow(dead_code)]
        impl<K, V> $map<K, V> {
            #[inline]
            pub(crate) const fn new() -> Self {
                Self {
                    raw: $raw_map::new(),
                    _key: PhantomData,
                }
            }
        }

        #[allow(dead_code)]
        impl<K: CompactU64Key, V> $map<K, V> {
            #[inline]
            pub(crate) fn len(&self) -> usize {
                self.raw.len()
            }

            #[inline]
            pub(crate) fn is_empty(&self) -> bool {
                self.raw.is_empty()
            }

            #[inline]
            pub(crate) fn clear(&mut self) {
                self.raw.clear();
            }

            #[inline]
            pub(crate) fn reserve(&mut self, additional: usize) {
                self.raw.reserve(additional);
            }

            #[inline]
            pub(crate) fn contains_key(&self, key: &K) -> bool {
                self.raw.contains_key(key.to_u64())
            }

            #[inline]
            pub(crate) fn get(&self, key: &K) -> Option<&V> {
                self.raw.get(key.to_u64())
            }

            #[inline]
            pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
                self.raw.get_mut(key.to_u64())
            }

            #[inline]
            pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
                self.raw.insert(key.to_u64(), value)
            }

            #[inline]
            pub(crate) fn get_or_insert_with<F: FnOnce() -> V>(
                &mut self,
                key: K,
                make: F,
            ) -> Option<&mut V> {
                self.raw.get_or_insert_with(key.to_u64(), make)
            }

            #[inline]
            pub(crate) fn get_or_default(&mut self, key: K) -> Option<&mut V>
            where
                V: Default,
            {
                self.raw.get_or_insert_with(key.to_u64(), V::default)
            }

            #[inline]
            pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
                self.raw.remove(key.to_u64())
            }

            #[inline]
            pub(crate) fn retain<F>(&mut self, mut f: F)
            where
                F: FnMut(K, &mut V) -> bool,
            {
                self.raw.retain(|raw_k, v| f(K::from_u64(raw_k), v));
            }

            #[inline]
            pub(crate) fn for_each_mut<F>(&mut self, mut f: F)
            where
                F: FnMut(K, &mut V),
            {
                self.raw.for_each_mut(|raw_k, v| f(K::from_u64(raw_k), v));
            }

            #[inline]
            pub(crate) fn iter(&self) -> impl Iterator<Item = (K, &V)> + '_ {
                self.raw.iter().map(|(raw_k, v)| (K::from_u64(raw_k), v))
            }

            #[inline]
            pub(crate) fn keys(&self) -> impl Iterator<Item = K> + '_ {
                self.raw.keys().map(K::from_u64)
            }

            #[inline]
            pub(crate) fn values(&self) -> impl Iterator<Item = &V> + '_ {
                self.raw.values()
            }

            #[inline]
            pub(crate) fn drain_pairs(&mut self) -> Vec<(K, V)> {
                self.raw
                    .drain()
                    .into_iter()
                    .map(|(raw_k, v)| (K::from_u64(raw_k), v))
                    .collect()
            }
        }

        #[derive(Debug)]
        pub(crate) struct $set<K> {
            inner: Option<Box<$index_name>>,
            _key: PhantomData<K>,
        }

        impl<K> Default for $set<K> {
            #[inline]
            fn default() -> Self {
                Self::new()
            }
        }

        impl<K> Clone for $set<K> {
            fn clone(&self) -> Self {
                match self.inner.as_deref() {
                    Some(inner) if !inner.is_empty() => Self {
                        inner: Some(Box::new(inner.clone())),
                        _key: PhantomData,
                    },
                    _ => Self::new(),
                }
            }
        }

        #[allow(dead_code)]
        impl<K> $set<K> {
            #[inline]
            pub(crate) const fn new() -> Self {
                Self {
                    inner: None,
                    _key: PhantomData,
                }
            }
        }

        #[allow(dead_code)]
        impl<K: CompactU64Key> $set<K> {
            #[inline(never)]
            fn alloc_inner(&mut self) -> &mut $index_name {
                self.inner
                    .get_or_insert_with(|| Box::new($index_name::new()))
            }

            #[inline]
            pub(crate) fn len(&self) -> usize {
                self.inner.as_deref().map_or(0, $index_name::len)
            }

            #[inline]
            pub(crate) fn is_empty(&self) -> bool {
                self.inner.as_deref().is_none_or($index_name::is_empty)
            }

            #[inline]
            pub(crate) fn clear(&mut self) {
                if let Some(inner) = self.inner.as_deref_mut() {
                    inner.clear();
                }
            }

            #[inline]
            pub(crate) fn contains(&self, key: &K) -> bool {
                self.inner
                    .as_deref()
                    .is_some_and(|inner| inner.get(key.to_u64()).is_some())
            }

            #[inline]
            pub(crate) fn insert(&mut self, key: K) -> bool {
                self.alloc_inner().reserve_slot(key.to_u64(), 0).is_err()
            }

            #[inline]
            pub(crate) fn remove(&mut self, key: &K) -> bool {
                self.inner
                    .as_deref_mut()
                    .is_some_and(|inner| inner.remove(key.to_u64()).is_some())
            }

            #[inline]
            pub(crate) fn iter(&self) -> impl Iterator<Item = K> + '_ {
                U64KeysIter(self.inner.as_deref().map($index_name::keys)).map(K::from_u64)
            }
        }

        impl<K: CompactU64Key> FromIterator<K> for $set<K> {
            fn from_iter<T: IntoIterator<Item = K>>(iter: T) -> Self {
                let mut set = Self::new();
                for k in iter {
                    set.insert(k);
                }
                set
            }
        }
    };
}

define_u64_hash_family!(
    index: U64HashIndex,
    map_type: HashMap<u64, u32>,
    new_map: HashMap::new(),
    u32_map: CompactU64U32Map,
    raw_inner: CompactU64HashMapInner,
    raw_map: CompactU64RawHashMap,
    map: CompactU64HashMap,
    set: CompactU64HashSet
);

define_u64_hash_family!(
    index: FastU64HashIndex,
    map_type: HashMap<u64, u32, FastBuildHasher>,
    new_map: HashMap::with_hasher(FastBuildHasher::default()),
    u32_map: CompactFastU64U32Map,
    raw_inner: CompactFastU64HashMapInner,
    raw_map: CompactFastU64RawHashMap,
    map: CompactFastU64HashMap,
    set: CompactFastU64HashSet
);

// =========================================================================
// Monomorphization-collapsed `String`-keyed hash map and set
// =========================================================================

#[derive(Debug, Default)]
struct StringHashIndex(HashMap<String, u32>);

#[allow(dead_code)]
impl StringHashIndex {
    #[inline]
    fn new() -> Self {
        Self(HashMap::new())
    }

    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline(never)]
    fn clear(&mut self) {
        self.0.clear();
    }

    #[inline(never)]
    fn get(&self, key: &str) -> Option<u32> {
        self.0.get(key).copied()
    }

    #[inline(never)]
    fn insert(&mut self, key: String, val: u32) -> Option<u32> {
        self.0.insert(key, val)
    }

    #[inline(never)]
    fn remove(&mut self, key: &str) -> Option<u32> {
        self.0.remove(key)
    }

    #[inline(never)]
    fn get_slot(&self, key: &str) -> Option<usize> {
        usize::try_from(*self.0.get(key)?).ok()
    }

    #[inline(never)]
    fn allocate_slot(
        &mut self,
        free: &mut Vec<u32>,
        slots_len: usize,
        key: String,
    ) -> Option<SlotTarget> {
        match self.0.entry(key) {
            hash_map::Entry::Occupied(occupied) => usize::try_from(*occupied.get())
                .ok()
                .map(SlotTarget::Existing),
            hash_map::Entry::Vacant(vacant) => {
                if let Some(reused) = free.pop() {
                    if let Ok(idx) = usize::try_from(reused) {
                        vacant.insert(reused);
                        Some(SlotTarget::Reuse(idx))
                    } else {
                        None
                    }
                } else {
                    let slot = u32::try_from(slots_len).ok()?;
                    vacant.insert(slot);
                    Some(SlotTarget::Push)
                }
            }
        }
    }

    #[inline(never)]
    fn release_slot(&mut self, free: &mut Vec<u32>, key: &str) -> Option<usize> {
        let slot = self.0.remove(key)?;
        let idx = usize::try_from(slot).ok()?;
        free.push(slot);
        Some(idx)
    }

    #[inline(never)]
    fn reserve_slot(&mut self, key: String, candidate_slot: u32) -> Result<u32, u32> {
        match self.0.entry(key) {
            hash_map::Entry::Occupied(occupied) => Ok(*occupied.get()),
            hash_map::Entry::Vacant(vacant) => {
                vacant.insert(candidate_slot);
                Err(candidate_slot)
            }
        }
    }

    #[inline(never)]
    fn retain_dyn(&mut self, keep: &mut dyn FnMut(&str, &mut u32) -> bool) {
        self.0.retain(|k, slot| keep(k.as_str(), slot));
    }

    #[inline(never)]
    fn for_each_dyn(&self, f: &mut dyn FnMut(&str, u32)) {
        for (k, &slot) in &self.0 {
            f(k.as_str(), slot);
        }
    }

    #[inline]
    fn iter(&self) -> hash_map::Iter<'_, String, u32> {
        self.0.iter()
    }

    #[inline]
    fn keys(&self) -> hash_map::Keys<'_, String, u32> {
        self.0.keys()
    }

    #[inline]
    fn values(&self) -> hash_map::Values<'_, String, u32> {
        self.0.values()
    }
}

impl Clone for StringHashIndex {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[derive(Debug)]
pub(crate) struct CompactStringU32Map<V> {
    inner: Option<Box<StringHashIndex>>,
    _val: PhantomData<V>,
}

impl<V> Default for CompactStringU32Map<V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<V> Clone for CompactStringU32Map<V> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.is_empty() => Self {
                inner: Some(Box::new(inner.clone())),
                _val: PhantomData,
            },
            _ => Self::new(),
        }
    }
}

#[allow(dead_code)]
impl<V> CompactStringU32Map<V> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            inner: None,
            _val: PhantomData,
        }
    }
}

#[allow(dead_code)]
impl<V: CompactU32Val> CompactStringU32Map<V> {
    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut StringHashIndex {
        self.inner
            .get_or_insert_with(|| Box::new(StringHashIndex::new()))
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, StringHashIndex::len)
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.inner.as_deref().is_none_or(StringHashIndex::is_empty)
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.clear();
        }
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.get(key).is_some())
    }

    #[inline]
    pub(crate) fn get(&self, key: &str) -> Option<V> {
        self.inner.as_deref()?.get(key).map(V::from_u32)
    }

    #[inline]
    pub(crate) fn insert(&mut self, key: String, val: V) -> Option<V> {
        self.alloc_inner()
            .insert(key, val.to_u32())
            .map(V::from_u32)
    }

    #[inline]
    pub(crate) fn remove(&mut self, key: &str) -> Option<V> {
        self.inner.as_deref_mut()?.remove(key).map(V::from_u32)
    }

    pub(crate) fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&str, &mut V) -> bool,
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        inner.retain_dyn(&mut |k, raw_v| {
            let mut val = V::from_u32(*raw_v);
            let keep = f(k, &mut val);
            if keep {
                *raw_v = val.to_u32();
            }
            keep
        });
    }

    #[inline]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, V)> + '_ {
        StringU32Iter(self.inner.as_deref().map(StringHashIndex::iter))
            .map(|(k, v)| (k, V::from_u32(v)))
    }

    #[inline]
    pub(crate) fn keys(&self) -> impl Iterator<Item = &String> + '_ {
        StringKeysIter(self.inner.as_deref().map(StringHashIndex::keys))
    }
}

#[derive(Debug)]
struct CompactStringHashMapInner<V> {
    index: StringHashIndex,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<V> CompactStringHashMapInner<V> {
    #[inline]
    fn new() -> Self {
        Self {
            index: StringHashIndex::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct CompactStringHashMap<V> {
    inner: Option<Box<CompactStringHashMapInner<V>>>,
}

impl<V> Default for CompactStringHashMap<V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Clone> Clone for CompactStringHashMap<V> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.index.is_empty() => Self {
                inner: Some(Box::new(CompactStringHashMapInner {
                    index: inner.index.clone(),
                    slots: inner.slots.clone(),
                    free: inner.free.clone(),
                })),
            },
            _ => Self::new(),
        }
    }
}

#[allow(dead_code)]
impl<V> CompactStringHashMap<V> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut CompactStringHashMapInner<V> {
        self.inner
            .get_or_insert_with(|| Box::new(CompactStringHashMapInner::new()))
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, |inner| inner.index.len())
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.inner
            .as_deref()
            .is_none_or(|inner| inner.index.is_empty())
    }

    pub(crate) fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.index.clear();
            inner.slots.clear();
            inner.free.clear();
        }
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.index.get(key).is_some())
    }

    #[inline]
    pub(crate) fn get(&self, key: &str) -> Option<&V> {
        let inner = self.inner.as_deref()?;
        let idx = inner.index.get_slot(key)?;
        inner.slots.get(idx)?.as_ref()
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        let inner = self.inner.as_deref_mut()?;
        let idx = inner.index.get_slot(key)?;
        inner.slots.get_mut(idx)?.as_mut()
    }

    pub(crate) fn insert(&mut self, key: String, value: V) -> Option<V> {
        let inner = self.alloc_inner();
        match inner
            .index
            .allocate_slot(&mut inner.free, inner.slots.len(), key)?
        {
            SlotTarget::Existing(idx) | SlotTarget::Reuse(idx) => {
                inner.slots.get_mut(idx)?.replace(value)
            }
            SlotTarget::Push => {
                inner.slots.push(Some(value));
                None
            }
        }
    }

    fn insert_at(&mut self, key: String, value: V) -> Option<&mut V> {
        let inner = self.alloc_inner();
        match inner
            .index
            .allocate_slot(&mut inner.free, inner.slots.len(), key)?
        {
            SlotTarget::Existing(idx) => inner.slots.get_mut(idx)?.as_mut(),
            SlotTarget::Reuse(idx) => Some(inner.slots.get_mut(idx)?.insert(value)),
            SlotTarget::Push => {
                inner.slots.push(Some(value));
                inner.slots.last_mut()?.as_mut()
            }
        }
    }

    #[inline]
    pub(crate) fn get_or_insert_with<F: FnOnce() -> V>(
        &mut self,
        key: String,
        make: F,
    ) -> Option<&mut V> {
        if let Some(idx) = self.inner.as_deref().and_then(|i| i.index.get_slot(&key)) {
            return self.inner.as_deref_mut()?.slots.get_mut(idx)?.as_mut();
        }
        self.insert_at(key, make())
    }

    pub(crate) fn remove(&mut self, key: &str) -> Option<V> {
        let inner = self.inner.as_deref_mut()?;
        let idx = inner.index.release_slot(&mut inner.free, key)?;
        inner.slots.get_mut(idx)?.take()
    }

    pub(crate) fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&str, &mut V) -> bool,
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        let free = &mut inner.free;
        inner.index.retain_dyn(&mut |key, slot| {
            let slot_idx = *slot;
            let Some(idx) = usize::try_from(slot_idx).ok() else {
                return false;
            };
            let Some(cell) = slots.get_mut(idx) else {
                return false;
            };
            let Some(val) = cell.as_mut() else {
                return false;
            };
            if f(key, val) {
                true
            } else {
                *cell = None;
                free.push(slot_idx);
                false
            }
        });
    }

    pub(crate) fn for_each_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(&str, &mut V),
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        inner.index.for_each_dyn(&mut |key, slot| {
            if let Some(val) = usize::try_from(slot)
                .ok()
                .and_then(|idx| slots.get_mut(idx))
                .and_then(Option::as_mut)
            {
                f(key, val);
            }
        });
    }

    #[inline]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &V)> + '_ {
        match self.inner.as_deref() {
            Some(inner) => StringMapIter {
                index: Some(inner.index.iter()),
                slots: &inner.slots,
            },
            None => StringMapIter {
                index: None,
                slots: &[],
            },
        }
    }

    #[inline]
    pub(crate) fn keys(&self) -> impl Iterator<Item = &String> + '_ {
        StringKeysIter(self.inner.as_deref().map(|inner| inner.index.keys()))
    }

    #[inline]
    pub(crate) fn values(&self) -> impl Iterator<Item = &V> + '_ {
        self.inner
            .as_deref()
            .map_or(&[][..], |inner| inner.slots.as_slice())
            .iter()
            .flatten()
    }
}

#[derive(Debug, Default)]
pub(crate) struct CompactStringHashSet {
    inner: Option<Box<StringHashIndex>>,
}

impl Clone for CompactStringHashSet {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.is_empty() => Self {
                inner: Some(Box::new(inner.clone())),
            },
            _ => Self::new(),
        }
    }
}

#[allow(dead_code)]
impl CompactStringHashSet {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut StringHashIndex {
        self.inner
            .get_or_insert_with(|| Box::new(StringHashIndex::new()))
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, StringHashIndex::len)
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.inner.as_deref().is_none_or(StringHashIndex::is_empty)
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.clear();
        }
    }

    #[inline]
    pub(crate) fn contains(&self, key: &str) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.get(key).is_some())
    }

    #[inline]
    pub(crate) fn insert(&mut self, key: String) -> bool {
        self.alloc_inner().reserve_slot(key, 0).is_err()
    }

    #[inline]
    pub(crate) fn remove(&mut self, key: &str) -> bool {
        self.inner
            .as_deref_mut()
            .is_some_and(|inner| inner.remove(key).is_some())
    }

    #[inline]
    pub(crate) fn iter(&self) -> impl Iterator<Item = &String> + '_ {
        StringKeysIter(self.inner.as_deref().map(StringHashIndex::keys))
    }
}

#[derive(Debug)]
struct KeyBucket<K, V> {
    first: (K, V),
    extra: Vec<(K, V)>,
}

/// Hash-bucketed map for arbitrary `Hash + Eq` keys backed by the shared
/// `CompactU64HashMap<u64, _>` index. Preserves O(1) average lookup without
/// emitting a separate `hashbrown::RawTable` monomorphization per key type.
/// Stores the first entry inline so non-colliding keys incur zero extra
/// per-entry heap allocations.
#[derive(Debug)]
pub(crate) struct CompactKeyHashMap<K, V> {
    buckets: CompactU64HashMap<u64, KeyBucket<K, V>>,
}

impl<K, V> Default for CompactKeyHashMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(dead_code)]
impl<K, V> CompactKeyHashMap<K, V> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            buckets: CompactU64HashMap::new(),
        }
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }
}

#[allow(dead_code)]
impl<K: std::hash::Hash + Eq, V> CompactKeyHashMap<K, V> {
    #[inline]
    fn hash_key<Q: std::hash::Hash + ?Sized>(key: &Q) -> u64 {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        h.finish()
    }

    pub(crate) fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: std::borrow::Borrow<Q>,
        Q: std::hash::Hash + Eq + ?Sized,
    {
        self.get(key).is_some()
    }

    pub(crate) fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
        Q: std::hash::Hash + Eq + ?Sized,
    {
        let h = Self::hash_key(key);
        let bucket = self.buckets.get(&h)?;
        if bucket.first.0.borrow() == key {
            return Some(&bucket.first.1);
        }
        bucket
            .extra
            .iter()
            .find(|(k, _)| k.borrow() == key)
            .map(|(_, v)| v)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let h = Self::hash_key(&key);
        if let Some(bucket) = self.buckets.get_mut(&h) {
            if bucket.first.0 == key {
                return Some(std::mem::replace(&mut bucket.first.1, value));
            }
            if let Some((_, existing)) = bucket.extra.iter_mut().find(|(k, _)| *k == key) {
                return Some(std::mem::replace(existing, value));
            }
            bucket.extra.push((key, value));
            None
        } else {
            self.buckets.insert(
                h,
                KeyBucket {
                    first: (key, value),
                    extra: Vec::new(),
                },
            );
            None
        }
    }
}
