//! Minimal monomorphization-collapsed `u64`-keyed ordered map and set backed
//! by a single `BTreeMap<u64, u32>` key index.
//!
//! Sharing `BTreeMap<u64, u32>` with `primer-plan`'s `CompactMap<u64, V>` lets
//! LTO deduplicate all `u64` B-tree machinery across the workspace with zero
//! `unsafe` code, pointer-sized inline footprint when empty, and preserved
//! O(log N) operations.

use std::collections::BTreeMap;
use std::collections::btree_map;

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
}
