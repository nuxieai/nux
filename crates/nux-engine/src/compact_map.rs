//! Minimal monomorphization-collapsed `u64`-keyed ordered map and set backed
//! by a single `BTreeMap<u64, u32>` key index.
//!
//! Sharing `BTreeMap<u64, u32>` with `primer-plan`'s `CompactMap<u64, V>` lets
//! LTO deduplicate all `u64` B-tree machinery across the workspace with zero
//! `unsafe` code and preserved O(log N) operations.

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

#[derive(Clone, Debug)]
pub(crate) struct CompactU64Map<V> {
    index: U64KeyIndex,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<V> Default for CompactU64Map<V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<V> CompactU64Map<V> {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            index: U64KeyIndex::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.index.len()
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.index.clear();
        self.slots.clear();
        self.free.clear();
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: &u64) -> bool {
        self.index.get(*key).is_some()
    }

    #[inline]
    pub(crate) fn get(&self, key: &u64) -> Option<&V> {
        let slot = self.index.get(*key)?;
        let idx = usize::try_from(slot).ok()?;
        self.slots.get(idx)?.as_ref()
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, key: &u64) -> Option<&mut V> {
        let slot = self.index.get(*key)?;
        let idx = usize::try_from(slot).ok()?;
        self.slots.get_mut(idx)?.as_mut()
    }

    pub(crate) fn insert(&mut self, key: u64, value: V) -> Option<V> {
        if let Some(candidate) = peek_next_slot_idx(&self.free, self.slots.len()) {
            match self.index.reserve_slot(key, candidate) {
                Ok(existing) => {
                    let idx = usize::try_from(existing).ok()?;
                    self.slots.get_mut(idx)?.replace(value)
                }
                Err(slot) => {
                    if let Some(reused) = self.free.pop() {
                        debug_assert_eq!(reused, slot);
                        if let Some(cell) = usize::try_from(reused)
                            .ok()
                            .and_then(|idx| self.slots.get_mut(idx))
                        {
                            *cell = Some(value);
                        }
                    } else {
                        self.slots.push(Some(value));
                    }
                    None
                }
            }
        } else if let Some(existing) = self.index.get(key) {
            let idx = usize::try_from(existing).ok()?;
            self.slots.get_mut(idx)?.replace(value)
        } else {
            None
        }
    }

    pub(crate) fn remove(&mut self, key: &u64) -> Option<V> {
        let slot = self.index.remove(*key)?;
        let idx = usize::try_from(slot).ok()?;
        let val = self.slots.get_mut(idx)?.take();
        self.free.push(slot);
        val
    }

    pub(crate) fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&u64, &mut V) -> bool,
    {
        let slots = &mut self.slots;
        let free = &mut self.free;
        self.index.retain_dyn(&mut |key, slot| {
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
