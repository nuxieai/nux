//! Monomorphization-collapsed ordered maps and sets with `BTreeMap`/`BTreeSet`
//! semantics and zero `unsafe` or panic sites.
//!
//! Rust monomorphizes the entire `alloc::collections::btree` machinery for
//! every distinct `(K, V)` pair (and separately for `BTreeSet<K>` via
//! `BTreeMap<K, SetValZST>`). In `wasm32` builds across `primer-plan`,
//! `nux-machine`, `nux-scene-driver`, and `nux-machine-session`, dozens of
//! internal `(u64, V)` and composite-key maps duplicate hundreds of kilobytes
//! of identical B-tree code.
//!
//! This module provides four complementary zero-`unsafe`, panic-free
//! containers:
//!
//! - [`CompactMap<K, V>`]: `#[inline(never)]` `KeyIndex<K>(BTreeMap<K, u32>)`
//!   plus a `Vec<Option<V>>` slab with an O(1) free list. All `CompactMap<K, V>`
//!   values sharing `K` share one `BTreeMap<K, u32>` instantiation with O(log N)
//!   lookup, insert, and remove and exact `Ord` iteration order.
//! - [`CompactSet<K>`]: Ordered set backed by the same `KeyIndex<K>` as
//!   [`CompactMap<K, V>`], eliminating separate `BTreeSet<K>` instantiations.
//! - [`EncodedMap<K, V>`] / [`EncodedSet<K>`]: Thin wrappers over [`CompactMap`]
//!   and [`CompactSet`] for `Copy` keys with an order-preserving bijection to a
//!   shared canonical integer key (`u64` or `(u64, u64)`), collapsing all ID
//!   newtypes and fixed-width integer tuples into two shared B-tree indices.
//! - [`SortedVecMap<K, V>`] / [`SortedVecSet<K>`]: Contiguous sorted `Vec`
//!   containers with O(N log N) batch construction (`from_unsorted_vec`) and
//!   O(log N) binary-search lookup for small bounded tables or build-once
//!   indices where instantiating a dedicated B-tree is unnecessary.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::btree_map;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::iter::FusedIterator;
use std::marker::PhantomData;
use std::ops::RangeBounds;

use crate::ids::{
    ComponentId, ElementId, ElementObjectId, ExitAnimationId, ObjectId, RegionId, RowId, SlotId,
};

// ============================================================================
// KeyIndex: non-V-generic BTreeMap<K, u32> core
// ============================================================================

#[doc(hidden)]
pub struct KeyIndex<K>(BTreeMap<K, u32>);

impl<K> KeyIndex<K> {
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

    #[inline]
    fn iter(&self) -> btree_map::Iter<'_, K, u32> {
        self.0.iter()
    }

    #[inline]
    fn into_iter(self) -> btree_map::IntoIter<K, u32> {
        self.0.into_iter()
    }

    #[inline]
    fn keys(&self) -> btree_map::Keys<'_, K, u32> {
        self.0.keys()
    }

    #[inline]
    fn into_keys(self) -> btree_map::IntoKeys<K, u32> {
        self.0.into_keys()
    }
}

impl<K: Clone> Clone for KeyIndex<K> {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K: Ord> KeyIndex<K> {
    #[inline(never)]
    fn get<Q>(&self, key: &Q) -> Option<u32>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.0.get(key).copied()
    }

    #[inline(never)]
    fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, u32)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.0.get_key_value(key).map(|(k, &v)| (k, v))
    }

    #[inline(never)]
    fn remove_entry<Q>(&mut self, key: &Q) -> Option<(K, u32)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.0.remove_entry(key)
    }

    /// Looks up `key` or inserts `(key, candidate_slot)` in one O(log N)
    /// traversal. Returns `Ok(existing_slot)` if `key` was already present,
    /// or `Err(candidate_slot)` if `key` was newly inserted.
    #[inline(never)]
    fn reserve_slot(&mut self, key: K, candidate_slot: u32) -> Result<u32, u32> {
        match self.0.entry(key) {
            btree_map::Entry::Occupied(occupied) => Ok(*occupied.get()),
            btree_map::Entry::Vacant(vacant) => {
                vacant.insert(candidate_slot);
                Err(candidate_slot)
            }
        }
    }

    #[inline(never)]
    fn entry(&mut self, key: K) -> btree_map::Entry<'_, K, u32> {
        self.0.entry(key)
    }

    #[inline(never)]
    fn vacant_insert(entry: btree_map::VacantEntry<'_, K, u32>, slot: u32) {
        entry.insert(slot);
    }

    #[inline(never)]
    fn retain_dyn(&mut self, keep: &mut dyn FnMut(&K, u32) -> bool) {
        self.0.retain(|k, &mut slot| keep(k, slot));
    }

    #[inline(never)]
    fn first_key_value(&self) -> Option<(&K, u32)> {
        self.0.first_key_value().map(|(k, &v)| (k, v))
    }

    #[inline(never)]
    fn last_key_value(&self) -> Option<(&K, u32)> {
        self.0.last_key_value().map(|(k, &v)| (k, v))
    }

    #[inline(never)]
    fn pop_first(&mut self) -> Option<(K, u32)> {
        self.0.pop_first()
    }

    #[inline(never)]
    fn pop_last(&mut self) -> Option<(K, u32)> {
        self.0.pop_last()
    }

    #[inline(never)]
    fn range<T, R>(&self, range: R) -> btree_map::Range<'_, K, u32>
    where
        T: Ord + ?Sized,
        K: Borrow<T>,
        R: RangeBounds<T>,
    {
        self.0.range(range)
    }
}

#[inline(never)]
fn next_index<'a, K>(iter: &mut btree_map::Iter<'a, K, u32>) -> Option<(&'a K, u32)> {
    iter.next().map(|(k, &slot)| (k, slot))
}

#[inline(never)]
fn next_back_index<'a, K>(iter: &mut btree_map::Iter<'a, K, u32>) -> Option<(&'a K, u32)> {
    iter.next_back().map(|(k, &slot)| (k, slot))
}

#[inline(never)]
fn next_owned_index<K>(iter: &mut btree_map::IntoIter<K, u32>) -> Option<(K, u32)> {
    iter.next()
}

#[inline(never)]
fn next_back_owned_index<K>(iter: &mut btree_map::IntoIter<K, u32>) -> Option<(K, u32)> {
    iter.next_back()
}

#[inline(never)]
fn next_range_index<'a, K>(iter: &mut btree_map::Range<'a, K, u32>) -> Option<(&'a K, u32)> {
    iter.next().map(|(k, &slot)| (k, slot))
}

#[inline(never)]
fn next_back_range_index<'a, K>(iter: &mut btree_map::Range<'a, K, u32>) -> Option<(&'a K, u32)> {
    iter.next_back().map(|(k, &slot)| (k, slot))
}

#[inline(never)]
fn push_free(free: &mut Vec<u32>, slot: u32) {
    free.push(slot);
}

#[inline(never)]
fn pop_free(free: &mut Vec<u32>) -> Option<u32> {
    free.pop()
}

#[inline(never)]
fn peek_next_slot_idx(free: &[u32], slots_len: usize) -> Option<u32> {
    if let Some(&slot) = free.last() {
        Some(slot)
    } else {
        u32::try_from(slots_len).ok()
    }
}

#[derive(Clone, Copy)]
enum InsertSlot {
    Slot(usize),
    Push,
    Full,
}

#[inline(never)]
fn prepare_insert_key<K: Ord>(
    index: &mut KeyIndex<K>,
    free: &mut Vec<u32>,
    slots_len: usize,
    key: K,
) -> InsertSlot {
    if let Some(candidate) = peek_next_slot_idx(free, slots_len) {
        match index.reserve_slot(key, candidate) {
            Ok(existing) => usize::try_from(existing).map_or(InsertSlot::Full, InsertSlot::Slot),
            Err(slot) => {
                if let Some(reused) = pop_free(free) {
                    debug_assert_eq!(reused, slot);
                    usize::try_from(reused).map_or(InsertSlot::Full, InsertSlot::Slot)
                } else {
                    debug_assert_eq!(slots_len, usize::try_from(slot).unwrap_or(usize::MAX));
                    InsertSlot::Push
                }
            }
        }
    } else if let Some(existing) = index.get(&key) {
        usize::try_from(existing).map_or(InsertSlot::Full, InsertSlot::Slot)
    } else {
        InsertSlot::Full
    }
}

#[inline(never)]
fn prepare_insert_raw<R: EncodedRawKey>(
    index: &mut R::Index,
    free: &mut Vec<u32>,
    slots_len: usize,
    raw: R,
) -> InsertSlot {
    if let Some(candidate) = peek_next_slot_idx(free, slots_len) {
        match index.reserve_slot(raw, candidate) {
            ReserveSlot::Existing(existing) => {
                usize::try_from(existing).map_or(InsertSlot::Full, InsertSlot::Slot)
            }
            ReserveSlot::Inserted(slot) => {
                if let Some(reused) = pop_free(free) {
                    debug_assert_eq!(reused, slot);
                    usize::try_from(reused).map_or(InsertSlot::Full, InsertSlot::Slot)
                } else {
                    debug_assert_eq!(slots_len, usize::try_from(slot).unwrap_or(usize::MAX));
                    InsertSlot::Push
                }
            }
            ReserveSlot::Full => InsertSlot::Full,
        }
    } else if let Some(existing) = index.get(raw) {
        usize::try_from(existing).map_or(InsertSlot::Full, InsertSlot::Slot)
    } else {
        InsertSlot::Full
    }
}

fn commit_slot_parts<'a, V>(
    slots: &'a mut Vec<Option<V>>,
    free: &mut Vec<u32>,
    slot: u32,
    value: V,
) -> Option<&'a mut V> {
    if let Some(reused) = pop_free(free) {
        debug_assert_eq!(reused, slot);
        let idx = usize::try_from(reused).ok()?;
        slots.get_mut(idx).map(|cell| cell.insert(value))
    } else {
        debug_assert_eq!(slots.len(), usize::try_from(slot).unwrap_or(usize::MAX));
        slots.push(Some(value));
        slots.last_mut().and_then(Option::as_mut)
    }
}

// ============================================================================
// CompactMap<K, V>
// ============================================================================

struct CompactMapInner<K, V> {
    index: KeyIndex<K>,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<K, V> CompactMapInner<K, V> {
    #[inline]
    const fn new() -> Self {
        Self {
            index: KeyIndex::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    #[inline]
    fn slot_ref(&self, slot: u32) -> Option<&V> {
        let idx = usize::try_from(slot).ok()?;
        self.slots.get(idx)?.as_ref()
    }

    #[inline]
    fn slot_mut(&mut self, slot: u32) -> Option<&mut V> {
        let idx = usize::try_from(slot).ok()?;
        self.slots.get_mut(idx)?.as_mut()
    }

    #[inline]
    fn release_slot(&mut self, slot: u32) -> Option<V> {
        let idx = usize::try_from(slot).ok()?;
        let value = self.slots.get_mut(idx)?.take()?;
        push_free(&mut self.free, slot);
        Some(value)
    }
}

/// Ordered map backed by a shared `BTreeMap<K, u32>` key index and a slab
/// `Vec<Option<V>>` with an O(1) free list.
///
/// The backing state is lazily boxed on first insertion so empty maps allocate
/// nothing and every `CompactMap<K, V>` has a single pointer footprint
/// (`size_of::<usize>()`), keeping large structs (such as `Session` and
/// `JsonValue`) smaller on the stack than with inline `BTreeMap`s.
pub struct CompactMap<K, V> {
    inner: Option<Box<CompactMapInner<K, V>>>,
}

impl<K, V> CompactMap<K, V> {
    #[inline]
    pub const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut CompactMapInner<K, V> {
        self.inner
            .get_or_insert_with(|| Box::new(CompactMapInner::new()))
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, |inner| inner.index.len())
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.inner
            .as_deref()
            .is_none_or(|inner| inner.index.is_empty())
    }

    pub fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.index.clear();
            inner.slots.clear();
            inner.free.clear();
        }
    }

    #[inline]
    pub fn iter(&self) -> Iter<'_, K, V> {
        match self.inner.as_deref() {
            Some(inner) => Iter {
                inner: Some(inner.index.iter()),
                slots: &inner.slots,
            },
            None => Iter {
                inner: None,
                slots: &[],
            },
        }
    }

    /// Visits every `(key, &mut value)` pair in sorted key order without `unsafe`.
    pub fn for_each_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(&K, &mut V),
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        for (k, &slot) in inner.index.iter() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| slots.get_mut(idx))
                .and_then(Option::as_mut)
            {
                f(k, v);
            }
        }
    }

    /// Fallibly visits every `(key, &mut value)` pair in sorted key order.
    pub fn try_for_each_mut<E, F>(&mut self, mut f: F) -> Result<(), E>
    where
        F: FnMut(&K, &mut V) -> Result<(), E>,
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return Ok(());
        };
        let slots = &mut inner.slots;
        for (k, &slot) in inner.index.iter() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| slots.get_mut(idx))
                .and_then(Option::as_mut)
            {
                f(k, v)?;
            }
        }
        Ok(())
    }

    /// Mutable iterator over values in arbitrary slab order (zero `unsafe`).
    #[inline]
    pub fn values_mut_unordered(&mut self) -> impl Iterator<Item = &mut V> {
        self.inner
            .as_deref_mut()
            .into_iter()
            .flat_map(|inner| inner.slots.iter_mut().filter_map(Option::as_mut))
    }

    #[inline]
    pub fn keys(&self) -> Keys<'_, K> {
        Keys {
            inner: self.inner.as_deref().map(|inner| inner.index.keys()),
        }
    }

    #[inline]
    pub fn into_keys(self) -> IntoKeys<K> {
        IntoKeys {
            inner: self.inner.map(|inner| inner.index.into_keys()),
        }
    }

    #[inline]
    pub fn values(&self) -> Values<'_, K, V> {
        Values { inner: self.iter() }
    }

    #[inline]
    pub fn into_values(self) -> IntoValues<K, V> {
        IntoValues {
            inner: self.into_iter(),
        }
    }
}

impl<K: Ord, V> CompactMap<K, V> {
    #[inline]
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let inner = self.inner.as_deref()?;
        let slot = inner.index.get(key)?;
        inner.slot_ref(slot)
    }

    #[inline]
    pub fn get_key_value<Q>(&self, key: &Q) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let inner = self.inner.as_deref()?;
        let (k, slot) = inner.index.get_key_value(key)?;
        Some((k, inner.slot_ref(slot)?))
    }

    #[inline]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let inner = self.inner.as_deref_mut()?;
        let slot = inner.index.get(key)?;
        inner.slot_mut(slot)
    }

    #[inline]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.index.get(key).is_some())
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let inner = self.alloc_inner();
        match prepare_insert_key(&mut inner.index, &mut inner.free, inner.slots.len(), key) {
            InsertSlot::Slot(idx) => inner.slots.get_mut(idx)?.replace(value),
            InsertSlot::Push => {
                inner.slots.push(Some(value));
                None
            }
            InsertSlot::Full => None,
        }
    }

    /// Looks up `key`, inserting `make_default()` if vacant, and returns a
    /// mutable reference to the value. Evaluates `make_default()` before
    /// mutating the index so unwinding leaves the map consistent.
    pub fn get_or_insert_with<F: FnOnce() -> V>(
        &mut self,
        key: K,
        make_default: F,
    ) -> Option<&mut V> {
        let inner = self.alloc_inner();
        match inner.index.entry(key) {
            btree_map::Entry::Occupied(occupied) => {
                let idx = usize::try_from(*occupied.get()).ok()?;
                inner.slots.get_mut(idx)?.as_mut()
            }
            btree_map::Entry::Vacant(vacant) => {
                let slot = peek_next_slot_idx(&inner.free, inner.slots.len())?;
                let value = make_default();
                KeyIndex::vacant_insert(vacant, slot);
                commit_slot_parts(&mut inner.slots, &mut inner.free, slot, value)
            }
        }
    }

    #[inline]
    pub fn get_or_insert(&mut self, key: K, default: V) -> Option<&mut V> {
        self.get_or_insert_with(key, || default)
    }

    #[inline]
    pub fn get_or_default(&mut self, key: K) -> Option<&mut V>
    where
        V: Default,
    {
        self.get_or_insert_with(key, V::default)
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let inner = self.inner.as_deref_mut()?;
        let (_, slot) = inner.index.remove_entry(key)?;
        inner.release_slot(slot)
    }

    pub fn remove_entry<Q>(&mut self, key: &Q) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let inner = self.inner.as_deref_mut()?;
        let (k, slot) = inner.index.remove_entry(key)?;
        Some((k, inner.release_slot(slot)?))
    }

    #[inline]
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&K, &mut V) -> bool,
    {
        self.retain_impl(&mut f);
    }

    #[inline(never)]
    fn retain_impl(&mut self, f: &mut dyn FnMut(&K, &mut V) -> bool) {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        let free = &mut inner.free;
        inner.index.retain_dyn(&mut |k, slot| {
            let Some(idx) = usize::try_from(slot).ok() else {
                return false;
            };
            let Some(cell) = slots.get_mut(idx) else {
                return false;
            };
            let Some(value) = cell.as_mut() else {
                return false;
            };
            if f(k, value) {
                true
            } else {
                *cell = None;
                push_free(free, slot);
                false
            }
        });
    }

    #[inline]
    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        let inner = self.inner.as_deref()?;
        let (k, slot) = inner.index.first_key_value()?;
        Some((k, inner.slot_ref(slot)?))
    }

    #[inline]
    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        let inner = self.inner.as_deref()?;
        let (k, slot) = inner.index.last_key_value()?;
        Some((k, inner.slot_ref(slot)?))
    }

    pub fn pop_first(&mut self) -> Option<(K, V)> {
        let inner = self.inner.as_deref_mut()?;
        let (k, slot) = inner.index.pop_first()?;
        Some((k, inner.release_slot(slot)?))
    }

    pub fn pop_last(&mut self) -> Option<(K, V)> {
        let inner = self.inner.as_deref_mut()?;
        let (k, slot) = inner.index.pop_last()?;
        Some((k, inner.release_slot(slot)?))
    }

    pub fn range<T, R>(&self, range: R) -> Range<'_, K, V>
    where
        T: Ord + ?Sized,
        K: Borrow<T>,
        R: RangeBounds<T>,
    {
        match self.inner.as_deref() {
            Some(inner) => Range {
                inner: Some(inner.index.range(range)),
                slots: &inner.slots,
            },
            None => Range {
                inner: None,
                slots: &[],
            },
        }
    }

    pub fn append(&mut self, other: &mut Self) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            std::mem::swap(self, other);
            return;
        }
        let taken = std::mem::take(other);
        for (k, v) in taken {
            self.insert(k, v);
        }
    }
}

impl<K, V> Default for CompactMap<K, V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone, V: Clone> Clone for CompactMap<K, V> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.index.is_empty() => Self {
                inner: Some(Box::new(CompactMapInner {
                    index: inner.index.clone(),
                    slots: inner.slots.clone(),
                    free: inner.free.clone(),
                })),
            },
            _ => Self::new(),
        }
    }
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for CompactMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: PartialEq, V: PartialEq> PartialEq for CompactMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<K: Eq, V: Eq> Eq for CompactMap<K, V> {}

impl<K: PartialOrd, V: PartialOrd> PartialOrd for CompactMap<K, V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.iter().partial_cmp(other.iter())
    }
}

impl<K: Ord, V: Ord> Ord for CompactMap<K, V> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.iter().cmp(other.iter())
    }
}

impl<K: Hash, V: Hash> Hash for CompactMap<K, V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for entry in self.iter() {
            entry.hash(state);
        }
    }
}

impl<K: Ord, V> FromIterator<(K, V)> for CompactMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut map = Self::new();
        map.extend(iter);
        map
    }
}

impl<K: Ord, V> Extend<(K, V)> for CompactMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

impl<K: Ord, V, const N: usize> From<[(K, V); N]> for CompactMap<K, V> {
    fn from(arr: [(K, V); N]) -> Self {
        let mut map = Self::new();
        for (k, v) in arr {
            map.insert(k, v);
        }
        map
    }
}

/// Borrowing iterator over keys of a [`CompactMap`] in sorted order.
pub struct Keys<'a, K> {
    inner: Option<btree_map::Keys<'a, K, u32>>,
}

impl<K> Clone for Keys<'_, K> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<'a, K> Iterator for Keys<'a, K> {
    type Item = &'a K;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.as_mut()?.next()
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<'a, K> DoubleEndedIterator for Keys<'a, K> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.as_mut()?.next_back()
    }
}

impl<K> ExactSizeIterator for Keys<'_, K> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<K> FusedIterator for Keys<'_, K> {}

/// Owning iterator over keys of a [`CompactMap`] in sorted order.
pub struct IntoKeys<K> {
    inner: Option<btree_map::IntoKeys<K, u32>>,
}

impl<K> Iterator for IntoKeys<K> {
    type Item = K;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.as_mut()?.next()
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<K> DoubleEndedIterator for IntoKeys<K> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.as_mut()?.next_back()
    }
}

impl<K> ExactSizeIterator for IntoKeys<K> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<K> FusedIterator for IntoKeys<K> {}

/// Borrowing iterator over entries of a [`CompactMap`] in sorted key order.
pub struct Iter<'a, K, V> {
    inner: Option<btree_map::Iter<'a, K, u32>>,
    slots: &'a [Option<V>],
}

impl<K, V> Clone for Iter<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            slots: self.slots,
        }
    }
}

impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.inner.as_mut()?;
        while let Some((k, slot)) = next_index(iter) {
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

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<'a, K, V> DoubleEndedIterator for Iter<'a, K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let iter = self.inner.as_mut()?;
        while let Some((k, slot)) = next_back_index(iter) {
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

impl<K, V> ExactSizeIterator for Iter<'_, K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<K, V> FusedIterator for Iter<'_, K, V> {}

/// Owning iterator over entries of a [`CompactMap`] in sorted key order.
pub struct IntoIter<K, V> {
    inner: Option<btree_map::IntoIter<K, u32>>,
    slots: Vec<Option<V>>,
}

impl<K, V> Iterator for IntoIter<K, V> {
    type Item = (K, V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.inner.as_mut()?;
        while let Some((k, slot)) = next_owned_index(iter) {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get_mut(idx))
                .and_then(Option::take)
            {
                return Some((k, v));
            }
        }
        None
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<K, V> DoubleEndedIterator for IntoIter<K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let iter = self.inner.as_mut()?;
        while let Some((k, slot)) = next_back_owned_index(iter) {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get_mut(idx))
                .and_then(Option::take)
            {
                return Some((k, v));
            }
        }
        None
    }
}

impl<K, V> ExactSizeIterator for IntoIter<K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<K, V> FusedIterator for IntoIter<K, V> {}

/// Borrowing iterator over values of a [`CompactMap`] in sorted key order.
pub struct Values<'a, K, V> {
    inner: Iter<'a, K, V>,
}

impl<K, V> Clone for Values<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<'a, K, V> Iterator for Values<'a, K, V> {
    type Item = &'a V;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(_, v)| v)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<'a, K, V> DoubleEndedIterator for Values<'a, K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(_, v)| v)
    }
}

impl<K, V> ExactSizeIterator for Values<'_, K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for Values<'_, K, V> {}

/// Owning iterator over values of a [`CompactMap`] in sorted key order.
pub struct IntoValues<K, V> {
    inner: IntoIter<K, V>,
}

impl<K, V> Iterator for IntoValues<K, V> {
    type Item = V;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(_, v)| v)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for IntoValues<K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(_, v)| v)
    }
}

impl<K, V> ExactSizeIterator for IntoValues<K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for IntoValues<K, V> {}

/// Sub-range iterator over entries of a [`CompactMap`].
pub struct Range<'a, K, V> {
    inner: Option<btree_map::Range<'a, K, u32>>,
    slots: &'a [Option<V>],
}

impl<K, V> Clone for Range<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            slots: self.slots,
        }
    }
}

impl<'a, K, V> Iterator for Range<'a, K, V> {
    type Item = (&'a K, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.inner.as_mut()?;
        while let Some((k, slot)) = next_range_index(iter) {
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

impl<'a, K, V> DoubleEndedIterator for Range<'a, K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let iter = self.inner.as_mut()?;
        while let Some((k, slot)) = next_back_range_index(iter) {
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

impl<K, V> FusedIterator for Range<'_, K, V> {}

impl<K, V> IntoIterator for CompactMap<K, V> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        match self.inner {
            Some(inner) => IntoIter {
                inner: Some(inner.index.into_iter()),
                slots: inner.slots,
            },
            None => IntoIter {
                inner: None,
                slots: Vec::new(),
            },
        }
    }
}

impl<'a, K, V> IntoIterator for &'a CompactMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

// ============================================================================
// CompactSet<K>: shares KeyIndex<K> with CompactMap<K, V>
// ============================================================================

/// Ordered set backed by the same `BTreeMap<K, u32>` index as [`CompactMap`],
/// avoiding separate `BTreeSet<K>` (`BTreeMap<K, SetValZST>`) monomorphizations.
pub struct CompactSet<K> {
    index: KeyIndex<K>,
}

impl<K> CompactSet<K> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            index: KeyIndex::new(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn clear(&mut self) {
        self.index.clear();
    }

    #[inline]
    pub fn iter(&self) -> btree_map::Keys<'_, K, u32> {
        self.index.keys()
    }
}

impl<K: Ord> CompactSet<K> {
    #[inline]
    pub fn contains<Q>(&self, value: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.index.get(value).is_some()
    }

    /// Inserts `value`, returning `true` if it was newly added.
    #[inline]
    pub fn insert(&mut self, value: K) -> bool {
        self.index.reserve_slot(value, 0).is_err()
    }

    #[inline]
    pub fn remove<Q>(&mut self, value: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.index.remove_entry(value).is_some()
    }

    #[inline]
    pub fn take<Q>(&mut self, value: &Q) -> Option<K>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.index.remove_entry(value).map(|(k, _)| k)
    }

    #[inline]
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&K) -> bool,
    {
        self.index.retain_dyn(&mut |k, _| f(k));
    }

    #[inline]
    pub fn first(&self) -> Option<&K> {
        self.index.first_key_value().map(|(k, _)| k)
    }

    #[inline]
    pub fn last(&self) -> Option<&K> {
        self.index.last_key_value().map(|(k, _)| k)
    }

    #[inline]
    pub fn pop_first(&mut self) -> Option<K> {
        self.index.pop_first().map(|(k, _)| k)
    }

    #[inline]
    pub fn pop_last(&mut self) -> Option<K> {
        self.index.pop_last().map(|(k, _)| k)
    }
}

impl<K> Default for CompactSet<K> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone> Clone for CompactSet<K> {
    fn clone(&self) -> Self {
        Self {
            index: self.index.clone(),
        }
    }
}

impl<K: fmt::Debug> fmt::Debug for CompactSet<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<K: PartialEq> PartialEq for CompactSet<K> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<K: Eq> Eq for CompactSet<K> {}

impl<K: PartialOrd> PartialOrd for CompactSet<K> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.iter().partial_cmp(other.iter())
    }
}

impl<K: Ord> Ord for CompactSet<K> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.iter().cmp(other.iter())
    }
}

impl<K: Hash> Hash for CompactSet<K> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for item in self.iter() {
            item.hash(state);
        }
    }
}

impl<K: Ord> FromIterator<K> for CompactSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        let mut set = Self::new();
        set.extend(iter);
        set
    }
}

impl<K: Ord> Extend<K> for CompactSet<K> {
    fn extend<I: IntoIterator<Item = K>>(&mut self, iter: I) {
        for item in iter {
            self.insert(item);
        }
    }
}

impl<K: Ord, const N: usize> From<[K; N]> for CompactSet<K> {
    fn from(arr: [K; N]) -> Self {
        let mut set = Self::new();
        for item in arr {
            set.insert(item);
        }
        set
    }
}

impl<K> IntoIterator for CompactSet<K> {
    type Item = K;
    type IntoIter = btree_map::IntoKeys<K, u32>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.index.into_keys()
    }
}

impl<'a, K> IntoIterator for &'a CompactSet<K> {
    type Item = &'a K;
    type IntoIter = btree_map::Keys<'a, K, u32>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

// ============================================================================
// EncodedKey / EncodedMap / EncodedSet: share ONE BTreeMap<u64, u32> index
// (1-level for `u64`, 2-level for `(u64, u64)`)
// ============================================================================

mod sealed {
    pub trait Sealed {}
    impl Sealed for u64 {}
    impl Sealed for (u64, u64) {}
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum ReserveSlot {
    Existing(u32),
    Inserted(u32),
    Full,
}

#[doc(hidden)]
pub trait RawKeyIndex<R: Copy + Ord>: Sized + 'static {
    type Iter<'a>: DoubleEndedIterator<Item = (R, u32)> + ExactSizeIterator + FusedIterator + 'a
    where
        Self: 'a;
    type IntoIter: DoubleEndedIterator<Item = (R, u32)> + ExactSizeIterator + FusedIterator;

    fn new_empty() -> Self;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool;
    fn clear(&mut self);
    fn get(&self, key: R) -> Option<u32>;
    fn reserve_slot(&mut self, key: R, candidate_slot: u32) -> ReserveSlot;
    fn remove_entry(&mut self, key: R) -> Option<(R, u32)>;
    fn retain_dyn(&mut self, keep: &mut dyn FnMut(R, u32) -> bool);
    fn first_key_value(&self) -> Option<(R, u32)>;
    fn last_key_value(&self) -> Option<(R, u32)>;
    fn pop_first(&mut self) -> Option<(R, u32)>;
    fn pop_last(&mut self) -> Option<(R, u32)>;
    fn iter(&self) -> Self::Iter<'_>;
    fn into_iter_raw(self) -> Self::IntoIter;
    fn clone_index(&self) -> Self;
}

#[doc(hidden)]
pub struct U64RawIter<'a>(btree_map::Iter<'a, u64, u32>);

impl Iterator for U64RawIter<'_> {
    type Item = (u64, u32);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        next_index(&mut self.0).map(|(&k, slot)| (k, slot))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for U64RawIter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        next_back_index(&mut self.0).map(|(&k, slot)| (k, slot))
    }
}

impl ExactSizeIterator for U64RawIter<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for U64RawIter<'_> {}

#[doc(hidden)]
pub struct U64RawIntoIter(btree_map::IntoIter<u64, u32>);

impl Iterator for U64RawIntoIter {
    type Item = (u64, u32);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        next_owned_index(&mut self.0)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl DoubleEndedIterator for U64RawIntoIter {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        next_back_owned_index(&mut self.0)
    }
}

impl ExactSizeIterator for U64RawIntoIter {
    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl FusedIterator for U64RawIntoIter {}

impl RawKeyIndex<u64> for KeyIndex<u64> {
    type Iter<'a> = U64RawIter<'a>;
    type IntoIter = U64RawIntoIter;

    #[inline]
    fn new_empty() -> Self {
        Self::new()
    }

    #[inline]
    fn len(&self) -> usize {
        KeyIndex::len(self)
    }

    #[inline]
    fn is_empty(&self) -> bool {
        KeyIndex::is_empty(self)
    }

    #[inline]
    fn clear(&mut self) {
        KeyIndex::clear(self);
    }

    #[inline]
    fn get(&self, key: u64) -> Option<u32> {
        KeyIndex::get(self, &key)
    }

    #[inline]
    fn reserve_slot(&mut self, key: u64, candidate_slot: u32) -> ReserveSlot {
        match KeyIndex::reserve_slot(self, key, candidate_slot) {
            Ok(existing) => ReserveSlot::Existing(existing),
            Err(inserted) => ReserveSlot::Inserted(inserted),
        }
    }

    #[inline]
    fn remove_entry(&mut self, key: u64) -> Option<(u64, u32)> {
        KeyIndex::remove_entry(self, &key)
    }

    #[inline]
    fn retain_dyn(&mut self, keep: &mut dyn FnMut(u64, u32) -> bool) {
        KeyIndex::retain_dyn(self, &mut |&k, slot| keep(k, slot));
    }

    #[inline]
    fn first_key_value(&self) -> Option<(u64, u32)> {
        KeyIndex::first_key_value(self).map(|(&k, slot)| (k, slot))
    }

    #[inline]
    fn last_key_value(&self) -> Option<(u64, u32)> {
        KeyIndex::last_key_value(self).map(|(&k, slot)| (k, slot))
    }

    #[inline]
    fn pop_first(&mut self) -> Option<(u64, u32)> {
        KeyIndex::pop_first(self)
    }

    #[inline]
    fn pop_last(&mut self) -> Option<(u64, u32)> {
        KeyIndex::pop_last(self)
    }

    #[inline]
    fn iter(&self) -> Self::Iter<'_> {
        U64RawIter(KeyIndex::iter(self))
    }

    #[inline]
    fn into_iter_raw(self) -> Self::IntoIter {
        U64RawIntoIter(KeyIndex::into_iter(self))
    }

    #[inline]
    fn clone_index(&self) -> Self {
        Clone::clone(self)
    }
}

/// Two-level ordered `(u64, u64) -> u32` index backed solely by `KeyIndex<u64>`
/// (`BTreeMap<u64, u32>`), eliminating the `BTreeMap<(u64, u64), u32>`
/// monomorphization while preserving exact lexicographical `Ord` semantics and
/// O(log N) operations.
///
/// Invariant: every bucket referenced by `outer` is `Some` and non-empty.
#[doc(hidden)]
pub struct PairU64KeyIndex {
    outer: KeyIndex<u64>,
    buckets: Vec<Option<KeyIndex<u64>>>,
    free_buckets: Vec<u32>,
    len: usize,
}

#[doc(hidden)]
pub struct PairU64RawIter<'a> {
    outer: btree_map::Iter<'a, u64, u32>,
    buckets: &'a [Option<KeyIndex<u64>>],
    front: Option<(u64, btree_map::Iter<'a, u64, u32>)>,
    back: Option<(u64, btree_map::Iter<'a, u64, u32>)>,
    remaining: usize,
}

impl Iterator for PairU64RawIter<'_> {
    type Item = ((u64, u64), u32);

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((hi, iter)) = self.front.as_mut() {
                if let Some((&lo, slot)) = next_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.front = None;
            }
            if let Some((&hi, bi)) = next_index(&mut self.outer) {
                if let Some(inner) = usize::try_from(bi)
                    .ok()
                    .and_then(|idx| self.buckets.get(idx))
                    .and_then(Option::as_ref)
                {
                    self.front = Some((hi, inner.iter()));
                }
                continue;
            }
            if let Some((hi, iter)) = self.back.as_mut() {
                if let Some((&lo, slot)) = next_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.back = None;
            }
            return None;
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl DoubleEndedIterator for PairU64RawIter<'_> {
    #[inline(never)]
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((hi, iter)) = self.back.as_mut() {
                if let Some((&lo, slot)) = next_back_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.back = None;
            }
            if let Some((&hi, bi)) = next_back_index(&mut self.outer) {
                if let Some(inner) = usize::try_from(bi)
                    .ok()
                    .and_then(|idx| self.buckets.get(idx))
                    .and_then(Option::as_ref)
                {
                    self.back = Some((hi, inner.iter()));
                }
                continue;
            }
            if let Some((hi, iter)) = self.front.as_mut() {
                if let Some((&lo, slot)) = next_back_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.front = None;
            }
            return None;
        }
    }
}

impl ExactSizeIterator for PairU64RawIter<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.remaining
    }
}

impl FusedIterator for PairU64RawIter<'_> {}

#[doc(hidden)]
pub struct PairU64RawIntoIter {
    outer: btree_map::IntoIter<u64, u32>,
    buckets: Vec<Option<KeyIndex<u64>>>,
    front: Option<(u64, btree_map::IntoIter<u64, u32>)>,
    back: Option<(u64, btree_map::IntoIter<u64, u32>)>,
    remaining: usize,
}

impl Iterator for PairU64RawIntoIter {
    type Item = ((u64, u64), u32);

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((hi, iter)) = self.front.as_mut() {
                if let Some((lo, slot)) = next_owned_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.front = None;
            }
            if let Some((hi, bi)) = next_owned_index(&mut self.outer) {
                if let Some(inner) = usize::try_from(bi)
                    .ok()
                    .and_then(|idx| self.buckets.get_mut(idx))
                    .and_then(Option::take)
                {
                    self.front = Some((hi, inner.into_iter()));
                }
                continue;
            }
            if let Some((hi, iter)) = self.back.as_mut() {
                if let Some((lo, slot)) = next_owned_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.back = None;
            }
            return None;
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl DoubleEndedIterator for PairU64RawIntoIter {
    #[inline(never)]
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((hi, iter)) = self.back.as_mut() {
                if let Some((lo, slot)) = next_back_owned_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.back = None;
            }
            if let Some((hi, bi)) = next_back_owned_index(&mut self.outer) {
                if let Some(inner) = usize::try_from(bi)
                    .ok()
                    .and_then(|idx| self.buckets.get_mut(idx))
                    .and_then(Option::take)
                {
                    self.back = Some((hi, inner.into_iter()));
                }
                continue;
            }
            if let Some((hi, iter)) = self.front.as_mut() {
                if let Some((lo, slot)) = next_back_owned_index(iter) {
                    self.remaining = self.remaining.saturating_sub(1);
                    return Some(((*hi, lo), slot));
                }
                self.front = None;
            }
            return None;
        }
    }
}

impl ExactSizeIterator for PairU64RawIntoIter {
    #[inline]
    fn len(&self) -> usize {
        self.remaining
    }
}

impl FusedIterator for PairU64RawIntoIter {}

impl RawKeyIndex<(u64, u64)> for PairU64KeyIndex {
    type Iter<'a> = PairU64RawIter<'a>;
    type IntoIter = PairU64RawIntoIter;

    #[inline]
    fn new_empty() -> Self {
        Self {
            outer: KeyIndex::new(),
            buckets: Vec::new(),
            free_buckets: Vec::new(),
            len: 0,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.len
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline(never)]
    fn clear(&mut self) {
        self.outer.clear();
        self.buckets.clear();
        self.free_buckets.clear();
        self.len = 0;
    }

    #[inline(never)]
    fn get(&self, key: (u64, u64)) -> Option<u32> {
        let bi = self.outer.get(&key.0)?;
        let idx = usize::try_from(bi).ok()?;
        self.buckets.get(idx)?.as_ref()?.get(&key.1)
    }

    #[inline(never)]
    fn reserve_slot(&mut self, key: (u64, u64), candidate_slot: u32) -> ReserveSlot {
        if let Some(bi) = self.outer.get(&key.0) {
            let Some(inner) = usize::try_from(bi)
                .ok()
                .and_then(|idx| self.buckets.get_mut(idx))
                .and_then(Option::as_mut)
            else {
                return ReserveSlot::Full;
            };
            return match inner.reserve_slot(key.1, candidate_slot) {
                Ok(existing) => ReserveSlot::Existing(existing),
                Err(inserted) => {
                    self.len = self.len.saturating_add(1);
                    ReserveSlot::Inserted(inserted)
                }
            };
        }
        let Some(bi) = peek_next_slot_idx(&self.free_buckets, self.buckets.len()) else {
            return ReserveSlot::Full;
        };
        let mut inner = KeyIndex::new();
        let _ = inner.reserve_slot(key.1, candidate_slot);
        let _ = self.outer.reserve_slot(key.0, bi);
        let _ = commit_slot_parts(&mut self.buckets, &mut self.free_buckets, bi, inner);
        self.len = self.len.saturating_add(1);
        ReserveSlot::Inserted(candidate_slot)
    }

    #[inline(never)]
    fn remove_entry(&mut self, key: (u64, u64)) -> Option<((u64, u64), u32)> {
        let bi = self.outer.get(&key.0)?;
        let idx = usize::try_from(bi).ok()?;
        let inner = self.buckets.get_mut(idx)?.as_mut()?;
        let (_, slot) = inner.remove_entry(&key.1)?;
        self.len = self.len.saturating_sub(1);
        if inner.is_empty() {
            let _ = self.outer.remove_entry(&key.0);
            if let Some(cell) = self.buckets.get_mut(idx) {
                *cell = None;
            }
            push_free(&mut self.free_buckets, bi);
        }
        Some((key, slot))
    }

    #[inline(never)]
    fn retain_dyn(&mut self, keep: &mut dyn FnMut((u64, u64), u32) -> bool) {
        // Restore cached `len` and prune any emptied outer buckets if `keep`
        // panics mid-traversal and the caller catches the unwind.
        struct RetainGuard<'a> {
            index: &'a mut PairU64KeyIndex,
            completed: bool,
        }

        impl Drop for RetainGuard<'_> {
            #[inline(never)]
            fn drop(&mut self) {
                if self.completed {
                    return;
                }
                let buckets = &mut self.index.buckets;
                let free_buckets = &mut self.index.free_buckets;
                let mut count = 0usize;
                self.index.outer.retain_dyn(&mut |_, bi| {
                    let Some(idx) = usize::try_from(bi).ok() else {
                        return false;
                    };
                    let Some(cell) = buckets.get_mut(idx) else {
                        return false;
                    };
                    let Some(inner) = cell.as_mut() else {
                        return false;
                    };
                    if inner.is_empty() {
                        *cell = None;
                        push_free(free_buckets, bi);
                        false
                    } else {
                        count = count.saturating_add(inner.len());
                        true
                    }
                });
                self.index.len = count;
            }
        }

        let mut guard = RetainGuard {
            index: self,
            completed: false,
        };
        let buckets = &mut guard.index.buckets;
        let free_buckets = &mut guard.index.free_buckets;
        let len = &mut guard.index.len;
        guard.index.outer.retain_dyn(&mut |&hi, bi| {
            let Some(idx) = usize::try_from(bi).ok() else {
                return false;
            };
            let Some(cell) = buckets.get_mut(idx) else {
                return false;
            };
            let Some(inner) = cell.as_mut() else {
                return false;
            };
            let before = inner.len();
            inner.retain_dyn(&mut |&lo, slot| keep((hi, lo), slot));
            *len = len.saturating_sub(before.saturating_sub(inner.len()));
            if inner.is_empty() {
                *cell = None;
                push_free(free_buckets, bi);
                false
            } else {
                true
            }
        });
        guard.completed = true;
    }

    #[inline(never)]
    fn first_key_value(&self) -> Option<((u64, u64), u32)> {
        let (&hi, bi) = self.outer.first_key_value()?;
        let idx = usize::try_from(bi).ok()?;
        let (&lo, slot) = self.buckets.get(idx)?.as_ref()?.first_key_value()?;
        Some(((hi, lo), slot))
    }

    #[inline(never)]
    fn last_key_value(&self) -> Option<((u64, u64), u32)> {
        let (&hi, bi) = self.outer.last_key_value()?;
        let idx = usize::try_from(bi).ok()?;
        let (&lo, slot) = self.buckets.get(idx)?.as_ref()?.last_key_value()?;
        Some(((hi, lo), slot))
    }

    #[inline(never)]
    fn pop_first(&mut self) -> Option<((u64, u64), u32)> {
        let (&hi, bi) = self.outer.first_key_value()?;
        let idx = usize::try_from(bi).ok()?;
        let inner = self.buckets.get_mut(idx)?.as_mut()?;
        let (lo, slot) = inner.pop_first()?;
        self.len = self.len.saturating_sub(1);
        if inner.is_empty() {
            let _ = self.outer.pop_first();
            if let Some(cell) = self.buckets.get_mut(idx) {
                *cell = None;
            }
            push_free(&mut self.free_buckets, bi);
        }
        Some(((hi, lo), slot))
    }

    #[inline(never)]
    fn pop_last(&mut self) -> Option<((u64, u64), u32)> {
        let (&hi, bi) = self.outer.last_key_value()?;
        let idx = usize::try_from(bi).ok()?;
        let inner = self.buckets.get_mut(idx)?.as_mut()?;
        let (lo, slot) = inner.pop_last()?;
        self.len = self.len.saturating_sub(1);
        if inner.is_empty() {
            let _ = self.outer.pop_last();
            if let Some(cell) = self.buckets.get_mut(idx) {
                *cell = None;
            }
            push_free(&mut self.free_buckets, bi);
        }
        Some(((hi, lo), slot))
    }

    #[inline]
    fn iter(&self) -> Self::Iter<'_> {
        PairU64RawIter {
            outer: self.outer.iter(),
            buckets: &self.buckets,
            front: None,
            back: None,
            remaining: self.len,
        }
    }

    #[inline]
    fn into_iter_raw(self) -> Self::IntoIter {
        PairU64RawIntoIter {
            outer: self.outer.into_iter(),
            buckets: self.buckets,
            front: None,
            back: None,
            remaining: self.len,
        }
    }

    #[inline(never)]
    fn clone_index(&self) -> Self {
        Self {
            outer: self.outer.clone(),
            buckets: self.buckets.clone(),
            free_buckets: self.free_buckets.clone(),
            len: self.len,
        }
    }
}

/// Sealed canonical raw key supported by [`EncodedKey`]: `u64` or `(u64, u64)`.
#[doc(hidden)]
pub trait EncodedRawKey: Copy + Ord + sealed::Sealed {
    #[doc(hidden)]
    type Index: RawKeyIndex<Self>;
}

impl EncodedRawKey for u64 {
    type Index = KeyIndex<u64>;
}

impl EncodedRawKey for (u64, u64) {
    type Index = PairU64KeyIndex;
}

/// Order-preserving bijection between a `Copy + Ord` key and a canonical raw
/// key (`u64` or `(u64, u64)`).
///
/// Implementors MUST preserve `Ord`:
/// `a.cmp(&b) == a.to_raw().cmp(&b.to_raw())` and `Self::from_raw(k.to_raw()) == k`.
pub trait EncodedKey: Copy + Ord {
    type Raw: EncodedRawKey;
    fn to_raw(self) -> Self::Raw;
    fn from_raw(raw: Self::Raw) -> Self;
}

#[inline]
const fn opt_u32_to_u64(opt: Option<u32>) -> u64 {
    match opt {
        None => 0,
        Some(v) => (v as u64).saturating_add(1),
    }
}

#[inline]
const fn u64_to_opt_u32(raw: u64) -> Option<u32> {
    match raw.checked_sub(1) {
        None => None,
        Some(v) => Some(v as u32),
    }
}

#[inline]
const fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    (hi as u64).wrapping_shl(32) | (lo as u64)
}

#[inline]
const fn unpack_u32_pair(raw: u64) -> (u32, u32) {
    (raw.wrapping_shr(32) as u32, raw as u32)
}

const _: () = assert!(core::mem::size_of::<usize>() <= core::mem::size_of::<u64>());

impl EncodedKey for u16 {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        raw as u16
    }
}

impl EncodedKey for u32 {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        raw as u32
    }
}

impl EncodedKey for usize {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        self as u64
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        raw as usize
    }
}

macro_rules! impl_row_id_encoded_key {
    ($($ty:ty),* $(,)?) => {$(
        impl EncodedKey for $ty {
            type Raw = u64;
            #[inline]
            fn to_raw(self) -> u64 {
                u64::from(self.number())
            }
            #[inline]
            fn from_raw(raw: u64) -> Self {
                Self::from_number(raw as u32)
            }
        }
    )*};
}

impl_row_id_encoded_key!(
    ComponentId,
    ElementId,
    ElementObjectId,
    ExitAnimationId,
    ObjectId,
    RegionId,
    SlotId,
);

impl EncodedKey for Option<u32> {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        opt_u32_to_u64(self)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        u64_to_opt_u32(raw)
    }
}

impl EncodedKey for Option<ObjectId> {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        opt_u32_to_u64(self.map(RowId::number))
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        u64_to_opt_u32(raw).map(ObjectId)
    }
}

impl EncodedKey for (u32, u32) {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        pack_u32_pair(self.0, self.1)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        unpack_u32_pair(raw)
    }
}

impl EncodedKey for (ObjectId, ElementId) {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        pack_u32_pair(self.0.0, self.1.0)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        let (a, b) = unpack_u32_pair(raw);
        (ObjectId(a), ElementId(b))
    }
}

impl EncodedKey for (ElementId, u32) {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        pack_u32_pair(self.0.0, self.1)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        let (a, b) = unpack_u32_pair(raw);
        (ElementId(a), b)
    }
}

impl EncodedKey for (Option<u32>, u16) {
    type Raw = u64;
    #[inline]
    fn to_raw(self) -> u64 {
        opt_u32_to_u64(self.0).wrapping_shl(16) | u64::from(self.1)
    }
    #[inline]
    fn from_raw(raw: u64) -> Self {
        (u64_to_opt_u32(raw.wrapping_shr(16)), raw as u16)
    }
}

impl EncodedKey for (Option<u32>, usize) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (opt_u32_to_u64(self.0), self.1 as u64)
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        (u64_to_opt_u32(raw.0), raw.1 as usize)
    }
}

impl EncodedKey for (Option<u32>, u32) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (opt_u32_to_u64(self.0), u64::from(self.1))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        (u64_to_opt_u32(raw.0), raw.1 as u32)
    }
}

impl EncodedKey for (Option<u32>, ObjectId) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (opt_u32_to_u64(self.0), u64::from(self.1.0))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        (u64_to_opt_u32(raw.0), ObjectId(raw.1 as u32))
    }
}

impl EncodedKey for (Option<u32>, RegionId) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (opt_u32_to_u64(self.0), u64::from(self.1.0))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        (u64_to_opt_u32(raw.0), RegionId(raw.1 as u32))
    }
}

impl EncodedKey for (ObjectId, Option<ObjectId>) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (
            u64::from(self.0.0),
            opt_u32_to_u64(self.1.map(RowId::number)),
        )
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        (ObjectId(raw.0 as u32), u64_to_opt_u32(raw.1).map(ObjectId))
    }
}

impl EncodedKey for (u32, u32, u16) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (pack_u32_pair(self.0, self.1), u64::from(self.2))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        let (a, b) = unpack_u32_pair(raw.0);
        (a, b, raw.1 as u16)
    }
}

impl EncodedKey for (u32, u32, u32) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (pack_u32_pair(self.0, self.1), u64::from(self.2))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        let (a, b) = unpack_u32_pair(raw.0);
        (a, b, raw.1 as u32)
    }
}

impl EncodedKey for (ElementId, u32, u16) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (pack_u32_pair(self.0.0, self.1), u64::from(self.2))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        let (a, b) = unpack_u32_pair(raw.0);
        (ElementId(a), b, raw.1 as u16)
    }
}

impl EncodedKey for (Option<u32>, ElementId, u32) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (opt_u32_to_u64(self.0), pack_u32_pair(self.1.0, self.2))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        let (e, s) = unpack_u32_pair(raw.1);
        (u64_to_opt_u32(raw.0), ElementId(e), s)
    }
}

impl EncodedKey for (u64, u64) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        self
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        raw
    }
}

impl EncodedKey for (u64, u16) {
    type Raw = (u64, u64);
    #[inline]
    fn to_raw(self) -> (u64, u64) {
        (self.0, u64::from(self.1))
    }
    #[inline]
    fn from_raw(raw: (u64, u64)) -> Self {
        (raw.0, raw.1 as u16)
    }
}

struct EncodedMapInner<R: EncodedRawKey, V> {
    index: R::Index,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<R: EncodedRawKey, V> EncodedMapInner<R, V> {
    #[inline]
    fn new() -> Self {
        Self {
            index: R::Index::new_empty(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    #[inline]
    fn slot_ref(&self, slot: u32) -> Option<&V> {
        let idx = usize::try_from(slot).ok()?;
        self.slots.get(idx)?.as_ref()
    }

    #[inline]
    fn slot_mut(&mut self, slot: u32) -> Option<&mut V> {
        let idx = usize::try_from(slot).ok()?;
        self.slots.get_mut(idx)?.as_mut()
    }

    #[inline]
    fn release_slot(&mut self, slot: u32) -> Option<V> {
        let idx = usize::try_from(slot).ok()?;
        let value = self.slots.get_mut(idx)?.take()?;
        push_free(&mut self.free, slot);
        Some(value)
    }
}

struct EncodedRawIter<'a, R: EncodedRawKey, V> {
    index: Option<<R::Index as RawKeyIndex<R>>::Iter<'a>>,
    slots: &'a [Option<V>],
}

impl<'a, R: EncodedRawKey, V> Iterator for EncodedRawIter<'a, R, V> {
    type Item = (R, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.index.as_mut()?;
        for (raw, slot) in iter.by_ref() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get(idx))
                .and_then(Option::as_ref)
            {
                return Some((raw, v));
            }
        }
        None
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.index
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<'a, R: EncodedRawKey, V> DoubleEndedIterator for EncodedRawIter<'a, R, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let iter = self.index.as_mut()?;
        while let Some((raw, slot)) = iter.next_back() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get(idx))
                .and_then(Option::as_ref)
            {
                return Some((raw, v));
            }
        }
        None
    }
}

impl<R: EncodedRawKey, V> ExactSizeIterator for EncodedRawIter<'_, R, V> {
    #[inline]
    fn len(&self) -> usize {
        self.index.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<R: EncodedRawKey, V> FusedIterator for EncodedRawIter<'_, R, V> {}

struct EncodedRawMap<R: EncodedRawKey, V> {
    inner: Option<Box<EncodedMapInner<R, V>>>,
}

impl<R: EncodedRawKey, V> EncodedRawMap<R, V> {
    #[inline]
    const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut EncodedMapInner<R, V> {
        self.inner
            .get_or_insert_with(|| Box::new(EncodedMapInner::new()))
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

    #[inline]
    fn get(&self, raw: R) -> Option<&V> {
        let inner = self.inner.as_deref()?;
        let slot = inner.index.get(raw)?;
        inner.slot_ref(slot)
    }

    #[inline]
    fn get_mut(&mut self, raw: R) -> Option<&mut V> {
        let inner = self.inner.as_deref_mut()?;
        let slot = inner.index.get(raw)?;
        inner.slot_mut(slot)
    }

    #[inline]
    fn contains_key(&self, raw: R) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.index.get(raw).is_some())
    }

    fn insert(&mut self, raw: R, value: V) -> Option<V> {
        let inner = self.alloc_inner();
        match prepare_insert_raw(&mut inner.index, &mut inner.free, inner.slots.len(), raw) {
            InsertSlot::Slot(idx) => inner.slots.get_mut(idx)?.replace(value),
            InsertSlot::Push => {
                inner.slots.push(Some(value));
                None
            }
            InsertSlot::Full => None,
        }
    }

    fn get_or_insert_with_dyn(
        &mut self,
        raw: R,
        make_default: &mut dyn FnMut() -> Option<V>,
    ) -> Option<&mut V> {
        if let Some(existing) = self.inner.as_deref().and_then(|i| i.index.get(raw)) {
            return self.inner.as_deref_mut()?.slot_mut(existing);
        }
        let inner = self.alloc_inner();
        let slot = peek_next_slot_idx(&inner.free, inner.slots.len())?;
        let value = make_default()?;
        match inner.index.reserve_slot(raw, slot) {
            ReserveSlot::Existing(existing) => inner.slot_mut(existing),
            ReserveSlot::Inserted(s) => {
                commit_slot_parts(&mut inner.slots, &mut inner.free, s, value)
            }
            ReserveSlot::Full => None,
        }
    }

    fn remove(&mut self, raw: R) -> Option<V> {
        let inner = self.inner.as_deref_mut()?;
        let (_, slot) = inner.index.remove_entry(raw)?;
        inner.release_slot(slot)
    }

    fn remove_entry(&mut self, raw: R) -> Option<(R, V)> {
        let inner = self.inner.as_deref_mut()?;
        let (r, slot) = inner.index.remove_entry(raw)?;
        Some((r, inner.release_slot(slot)?))
    }

    #[inline(never)]
    fn retain_dyn(&mut self, f: &mut dyn FnMut(R, &mut V) -> bool) {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        let free = &mut inner.free;
        inner.index.retain_dyn(&mut |raw, slot| {
            let Some(idx) = usize::try_from(slot).ok() else {
                return false;
            };
            let Some(cell) = slots.get_mut(idx) else {
                return false;
            };
            let Some(value) = cell.as_mut() else {
                return false;
            };
            if f(raw, value) {
                true
            } else {
                *cell = None;
                push_free(free, slot);
                false
            }
        });
    }

    fn pop_first(&mut self) -> Option<(R, V)> {
        let inner = self.inner.as_deref_mut()?;
        let (r, slot) = inner.index.pop_first()?;
        Some((r, inner.release_slot(slot)?))
    }

    fn pop_last(&mut self) -> Option<(R, V)> {
        let inner = self.inner.as_deref_mut()?;
        let (r, slot) = inner.index.pop_last()?;
        Some((r, inner.release_slot(slot)?))
    }

    fn raw_iter(&self) -> EncodedRawIter<'_, R, V> {
        match self.inner.as_deref() {
            Some(inner) => EncodedRawIter {
                index: Some(inner.index.iter()),
                slots: &inner.slots,
            },
            None => EncodedRawIter {
                index: None,
                slots: &[],
            },
        }
    }

    fn append(&mut self, other: &mut Self) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            std::mem::swap(self, other);
            return;
        }
        if let Some(inner) = other.inner.take() {
            let mut inner = *inner;
            for (r, slot) in inner.index.into_iter_raw() {
                if let Some(v) = usize::try_from(slot)
                    .ok()
                    .and_then(|idx| inner.slots.get_mut(idx))
                    .and_then(Option::take)
                {
                    self.insert(r, v);
                }
            }
        }
    }
}

impl<R: EncodedRawKey, V: Clone> Clone for EncodedRawMap<R, V> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.index.is_empty() => Self {
                inner: Some(Box::new(EncodedMapInner {
                    index: inner.index.clone_index(),
                    slots: inner.slots.clone(),
                    free: inner.free.clone(),
                })),
            },
            _ => Self::new(),
        }
    }
}

/// Ordered map over an [`EncodedKey`] backed by a shared `BTreeMap<u64, u32>`
/// index (1-level for `u64`, 2-level for `(u64, u64)`).
pub struct EncodedMap<K: EncodedKey, V> {
    raw: EncodedRawMap<K::Raw, V>,
    _key: PhantomData<K>,
}

impl<K: EncodedKey, V> EncodedMap<K, V> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            raw: EncodedRawMap::new(),
            _key: PhantomData,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.raw.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        self.raw.clear();
    }

    #[inline]
    pub fn get(&self, key: &K) -> Option<&V> {
        self.raw.get(key.to_raw())
    }

    #[inline]
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.raw.get_mut(key.to_raw())
    }

    #[inline]
    pub fn contains_key(&self, key: &K) -> bool {
        self.raw.contains_key(key.to_raw())
    }

    #[inline]
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.raw.insert(key.to_raw(), value)
    }

    #[inline]
    pub fn get_or_insert_with<F: FnOnce() -> V>(
        &mut self,
        key: K,
        make_default: F,
    ) -> Option<&mut V> {
        let mut f = Some(make_default);
        self.raw
            .get_or_insert_with_dyn(key.to_raw(), &mut || f.take().map(|func| func()))
    }

    #[inline]
    pub fn get_or_insert(&mut self, key: K, default: V) -> Option<&mut V> {
        let mut val = Some(default);
        self.raw
            .get_or_insert_with_dyn(key.to_raw(), &mut || val.take())
    }

    #[inline]
    pub fn get_or_default(&mut self, key: K) -> Option<&mut V>
    where
        V: Default,
    {
        self.raw
            .get_or_insert_with_dyn(key.to_raw(), &mut || Some(V::default()))
    }

    #[inline]
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.raw.remove(key.to_raw())
    }

    #[inline]
    pub fn remove_entry(&mut self, key: &K) -> Option<(K, V)> {
        self.raw
            .remove_entry(key.to_raw())
            .map(|(r, v)| (K::from_raw(r), v))
    }

    #[inline]
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(K, &mut V) -> bool,
    {
        self.raw.retain_dyn(&mut |raw, v| f(K::from_raw(raw), v));
    }

    pub fn for_each_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(K, &mut V),
    {
        let Some(inner) = self.raw.inner.as_deref_mut() else {
            return;
        };
        let slots = &mut inner.slots;
        for (raw, slot) in inner.index.iter() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| slots.get_mut(idx))
                .and_then(Option::as_mut)
            {
                f(K::from_raw(raw), v);
            }
        }
    }

    pub fn try_for_each_mut<E, F>(&mut self, mut f: F) -> Result<(), E>
    where
        F: FnMut(K, &mut V) -> Result<(), E>,
    {
        let Some(inner) = self.raw.inner.as_deref_mut() else {
            return Ok(());
        };
        let slots = &mut inner.slots;
        for (raw, slot) in inner.index.iter() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| slots.get_mut(idx))
                .and_then(Option::as_mut)
            {
                f(K::from_raw(raw), v)?;
            }
        }
        Ok(())
    }

    #[inline]
    pub fn first_key_value(&self) -> Option<(K, &V)> {
        let inner = self.raw.inner.as_deref()?;
        let (r, slot) = inner.index.first_key_value()?;
        Some((K::from_raw(r), inner.slot_ref(slot)?))
    }

    #[inline]
    pub fn last_key_value(&self) -> Option<(K, &V)> {
        let inner = self.raw.inner.as_deref()?;
        let (r, slot) = inner.index.last_key_value()?;
        Some((K::from_raw(r), inner.slot_ref(slot)?))
    }

    #[inline]
    pub fn pop_first(&mut self) -> Option<(K, V)> {
        self.raw.pop_first().map(|(r, v)| (K::from_raw(r), v))
    }

    #[inline]
    pub fn pop_last(&mut self) -> Option<(K, V)> {
        self.raw.pop_last().map(|(r, v)| (K::from_raw(r), v))
    }

    #[inline]
    fn raw_iter(&self) -> EncodedRawIter<'_, K::Raw, V> {
        self.raw.raw_iter()
    }

    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (K, &V)> + ExactSizeIterator + '_ {
        self.raw_iter().map(|(r, v)| (K::from_raw(r), v))
    }

    #[inline]
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = K> + ExactSizeIterator + '_ {
        self.raw_iter().map(|(r, _)| K::from_raw(r))
    }

    #[inline]
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator + '_ {
        self.raw_iter().map(|(_, v)| v)
    }

    #[inline]
    pub fn into_values(self) -> impl DoubleEndedIterator<Item = V> + ExactSizeIterator {
        self.into_iter().map(|(_, v)| v)
    }

    #[inline]
    pub fn append(&mut self, other: &mut Self) {
        self.raw.append(&mut other.raw);
    }
}

impl<K: EncodedKey, V> Default for EncodedMap<K, V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: EncodedKey, V: Clone> Clone for EncodedMap<K, V> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            raw: self.raw.clone(),
            _key: PhantomData,
        }
    }
}

impl<K: EncodedKey + fmt::Debug, V: fmt::Debug> fmt::Debug for EncodedMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: EncodedKey, V: PartialEq> PartialEq for EncodedMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.raw_iter().eq(other.raw_iter())
    }
}

impl<K: EncodedKey, V: Eq> Eq for EncodedMap<K, V> {}

impl<K: EncodedKey, V: PartialOrd> PartialOrd for EncodedMap<K, V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.raw_iter().partial_cmp(other.raw_iter())
    }
}

impl<K: EncodedKey, V: Ord> Ord for EncodedMap<K, V> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.raw_iter().cmp(other.raw_iter())
    }
}

impl<K: EncodedKey + Hash, V: Hash> Hash for EncodedMap<K, V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for (k, v) in self.iter() {
            k.hash(state);
            v.hash(state);
        }
    }
}

impl<K: EncodedKey, V> FromIterator<(K, V)> for EncodedMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut map = Self::new();
        map.extend(iter);
        map
    }
}

impl<K: EncodedKey, V> Extend<(K, V)> for EncodedMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

pub struct EncodedIntoIter<K: EncodedKey, V> {
    index: Option<<<K::Raw as EncodedRawKey>::Index as RawKeyIndex<K::Raw>>::IntoIter>,
    slots: Vec<Option<V>>,
    _key: PhantomData<K>,
}

impl<K: EncodedKey, V> Iterator for EncodedIntoIter<K, V> {
    type Item = (K, V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let iter = self.index.as_mut()?;
        for (r, slot) in iter.by_ref() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get_mut(idx))
                .and_then(Option::take)
            {
                return Some((K::from_raw(r), v));
            }
        }
        None
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.index
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<K: EncodedKey, V> DoubleEndedIterator for EncodedIntoIter<K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let iter = self.index.as_mut()?;
        while let Some((r, slot)) = iter.next_back() {
            if let Some(v) = usize::try_from(slot)
                .ok()
                .and_then(|idx| self.slots.get_mut(idx))
                .and_then(Option::take)
            {
                return Some((K::from_raw(r), v));
            }
        }
        None
    }
}

impl<K: EncodedKey, V> ExactSizeIterator for EncodedIntoIter<K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.index.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<K: EncodedKey, V> FusedIterator for EncodedIntoIter<K, V> {}

impl<K: EncodedKey, V> IntoIterator for EncodedMap<K, V> {
    type Item = (K, V);
    type IntoIter = EncodedIntoIter<K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        match self.raw.inner {
            Some(inner) => {
                let inner = *inner;
                EncodedIntoIter {
                    index: Some(inner.index.into_iter_raw()),
                    slots: inner.slots,
                    _key: PhantomData,
                }
            }
            None => EncodedIntoIter {
                index: None,
                slots: Vec::new(),
                _key: PhantomData,
            },
        }
    }
}

struct EncodedSetRawIter<'a, R: EncodedRawKey> {
    index: Option<<R::Index as RawKeyIndex<R>>::Iter<'a>>,
}

impl<R: EncodedRawKey> Iterator for EncodedSetRawIter<'_, R> {
    type Item = R;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.index.as_mut()?.next().map(|(r, _)| r)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.index
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<R: EncodedRawKey> DoubleEndedIterator for EncodedSetRawIter<'_, R> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.index.as_mut()?.next_back().map(|(r, _)| r)
    }
}

impl<R: EncodedRawKey> ExactSizeIterator for EncodedSetRawIter<'_, R> {
    #[inline]
    fn len(&self) -> usize {
        self.index.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<R: EncodedRawKey> FusedIterator for EncodedSetRawIter<'_, R> {}

/// Ordered set over an [`EncodedKey`] backed by the same shared
/// `BTreeMap<u64, u32>` index as [`EncodedMap`].
pub struct EncodedSet<K: EncodedKey> {
    inner: Option<Box<<K::Raw as EncodedRawKey>::Index>>,
    _key: PhantomData<K>,
}

impl<K: EncodedKey> EncodedSet<K> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            inner: None,
            _key: PhantomData,
        }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut <K::Raw as EncodedRawKey>::Index {
        self.inner
            .get_or_insert_with(|| Box::new(<K::Raw as EncodedRawKey>::Index::new_empty()))
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, RawKeyIndex::len)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.inner.as_deref().is_none_or(RawKeyIndex::is_empty)
    }

    #[inline]
    pub fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.clear();
        }
    }

    #[inline]
    pub fn contains(&self, key: &K) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.get(key.to_raw()).is_some())
    }

    #[inline]
    pub fn insert(&mut self, key: K) -> bool {
        matches!(
            self.alloc_inner().reserve_slot(key.to_raw(), 0),
            ReserveSlot::Inserted(_)
        )
    }

    #[inline]
    pub fn remove(&mut self, key: &K) -> bool {
        self.inner
            .as_deref_mut()
            .is_some_and(|inner| inner.remove_entry(key.to_raw()).is_some())
    }

    #[inline]
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(K) -> bool,
    {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.retain_dyn(&mut |raw, _| f(K::from_raw(raw)));
        }
    }

    #[inline]
    pub fn first(&self) -> Option<K> {
        self.inner
            .as_deref()?
            .first_key_value()
            .map(|(r, _)| K::from_raw(r))
    }

    #[inline]
    pub fn last(&self) -> Option<K> {
        self.inner
            .as_deref()?
            .last_key_value()
            .map(|(r, _)| K::from_raw(r))
    }

    #[inline]
    pub fn pop_first(&mut self) -> Option<K> {
        self.inner
            .as_deref_mut()?
            .pop_first()
            .map(|(r, _)| K::from_raw(r))
    }

    #[inline]
    pub fn pop_last(&mut self) -> Option<K> {
        self.inner
            .as_deref_mut()?
            .pop_last()
            .map(|(r, _)| K::from_raw(r))
    }

    fn raw_iter(&self) -> EncodedSetRawIter<'_, K::Raw> {
        EncodedSetRawIter {
            index: self.inner.as_deref().map(RawKeyIndex::iter),
        }
    }

    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = K> + ExactSizeIterator + '_ {
        self.raw_iter().map(K::from_raw)
    }
}

impl<K: EncodedKey> Default for EncodedSet<K> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: EncodedKey> Clone for EncodedSet<K> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.is_empty() => Self {
                inner: Some(Box::new(inner.clone_index())),
                _key: PhantomData,
            },
            _ => Self::new(),
        }
    }
}

impl<K: EncodedKey + fmt::Debug> fmt::Debug for EncodedSet<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<K: EncodedKey> PartialEq for EncodedSet<K> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.raw_iter().eq(other.raw_iter())
    }
}

impl<K: EncodedKey> Eq for EncodedSet<K> {}

impl<K: EncodedKey> PartialOrd for EncodedSet<K> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<K: EncodedKey> Ord for EncodedSet<K> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.raw_iter().cmp(other.raw_iter())
    }
}

impl<K: EncodedKey + Hash> Hash for EncodedSet<K> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        for item in self.iter() {
            item.hash(state);
        }
    }
}

impl<K: EncodedKey> FromIterator<K> for EncodedSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        let mut set = Self::new();
        set.extend(iter);
        set
    }
}

impl<K: EncodedKey> Extend<K> for EncodedSet<K> {
    fn extend<I: IntoIterator<Item = K>>(&mut self, iter: I) {
        for item in iter {
            self.insert(item);
        }
    }
}

pub struct EncodedSetIntoIter<K: EncodedKey> {
    inner: Option<<<K::Raw as EncodedRawKey>::Index as RawKeyIndex<K::Raw>>::IntoIter>,
    _key: PhantomData<K>,
}

impl<K: EncodedKey> Iterator for EncodedSetIntoIter<K> {
    type Item = K;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.as_mut()?.next().map(|(r, _)| K::from_raw(r))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner
            .as_ref()
            .map_or((0, Some(0)), Iterator::size_hint)
    }
}

impl<K: EncodedKey> DoubleEndedIterator for EncodedSetIntoIter<K> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner
            .as_mut()?
            .next_back()
            .map(|(r, _)| K::from_raw(r))
    }
}

impl<K: EncodedKey> ExactSizeIterator for EncodedSetIntoIter<K> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl<K: EncodedKey> FusedIterator for EncodedSetIntoIter<K> {}

impl<K: EncodedKey> IntoIterator for EncodedSet<K> {
    type Item = K;
    type IntoIter = EncodedSetIntoIter<K>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        EncodedSetIntoIter {
            inner: self.inner.map(|inner| (*inner).into_iter_raw()),
            _key: PhantomData,
        }
    }
}

// ============================================================================
// SortedVecMap<K, V> and SortedVecSet<K>
// ============================================================================

/// Contiguous sorted map stored as `Vec<(K, V)>` ordered by `K`.
///
/// Use [`SortedVecMap::from_unsorted_vec`] for O(N log N) build-once indices,
/// or incremental `insert`/`remove` ONLY on small bounded maps (for example
/// caches capped at a small constant). Unbounded mutable maps must use
/// [`CompactMap`] or [`EncodedMap`].
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SortedVecMap<K, V> {
    entries: Vec<(K, V)>,
}

impl<K, V> SortedVecMap<K, V> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[inline]
    pub fn iter(&self) -> SortedVecIter<'_, K, V> {
        SortedVecIter {
            inner: self.entries.iter(),
        }
    }

    #[inline]
    pub fn iter_mut(&mut self) -> SortedVecIterMut<'_, K, V> {
        SortedVecIterMut {
            inner: self.entries.iter_mut(),
        }
    }

    #[inline]
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> + ExactSizeIterator + '_ {
        self.entries.iter().map(|(k, _)| k)
    }

    #[inline]
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator + '_ {
        self.entries.iter().map(|(_, v)| v)
    }

    #[inline]
    pub fn values_mut(
        &mut self,
    ) -> impl DoubleEndedIterator<Item = &mut V> + ExactSizeIterator + '_ {
        self.entries.iter_mut().map(|(_, v)| v)
    }

    #[inline]
    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.entries.first().map(|(k, v)| (k, v))
    }

    #[inline]
    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.entries.last().map(|(k, v)| (k, v))
    }

    #[inline]
    pub fn pop_first(&mut self) -> Option<(K, V)> {
        if self.entries.is_empty() {
            None
        } else {
            Some(self.entries.remove(0))
        }
    }

    #[inline]
    pub fn pop_last(&mut self) -> Option<(K, V)> {
        self.entries.pop()
    }

    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&K, &mut V) -> bool,
    {
        self.entries.retain_mut(|(k, v)| f(k, v));
    }
}

impl<K: Ord, V> SortedVecMap<K, V> {
    /// Builds a [`SortedVecMap`] from an unsorted `Vec` in O(N log N) time.
    /// Duplicate keys keep the first key instance and the last value in input
    /// order, matching `BTreeMap::from_iter`.
    pub fn from_unsorted_vec(mut entries: Vec<(K, V)>) -> Self {
        if entries.len() <= 1 {
            return Self { entries };
        }
        crate::compact_sort::sort_by(&mut entries, |a, b| a.0.cmp(&b.0));
        let has_dups = entries
            .windows(2)
            .any(|w| matches!(w, [a, b] if a.0 == b.0));
        if !has_dups {
            return Self { entries };
        }
        let mut deduped = Vec::with_capacity(entries.len());
        let mut iter = entries.into_iter();
        if let Some(mut prev) = iter.next() {
            for next in iter {
                if prev.0 == next.0 {
                    prev.1 = next.1;
                } else {
                    deduped.push(prev);
                    prev = next;
                }
            }
            deduped.push(prev);
        }
        Self { entries: deduped }
    }

    #[inline]
    fn search<Q>(&self, key: &Q) -> Result<usize, usize>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.entries.binary_search_by(|(k, _)| k.borrow().cmp(key))
    }

    #[inline]
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let idx = self.search(key).ok()?;
        self.entries.get(idx).map(|(_, v)| v)
    }

    #[inline]
    pub fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let idx = self.search(key).ok()?;
        self.entries.get_mut(idx).map(|(_, v)| v)
    }

    #[inline]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.search(key).is_ok()
    }

    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        match self.search(&key) {
            Ok(idx) => self
                .entries
                .get_mut(idx)
                .map(|(_, v)| std::mem::replace(v, value)),
            Err(idx) => {
                self.entries.insert(idx, (key, value));
                None
            }
        }
    }

    pub fn get_or_insert_with<F: FnOnce() -> V>(
        &mut self,
        key: K,
        make_default: F,
    ) -> Option<&mut V> {
        match self.search(&key) {
            Ok(idx) => self.entries.get_mut(idx).map(|(_, v)| v),
            Err(idx) => {
                let value = make_default();
                self.entries.insert(idx, (key, value));
                self.entries.get_mut(idx).map(|(_, v)| v)
            }
        }
    }

    pub fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.search(key).ok().map(|idx| self.entries.remove(idx).1)
    }
}

impl<K, V> Default for SortedVecMap<K, V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: fmt::Debug, V: fmt::Debug> fmt::Debug for SortedVecMap<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: Ord, V> FromIterator<(K, V)> for SortedVecMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Self::from_unsorted_vec(iter.into_iter().collect())
    }
}

pub struct SortedVecIter<'a, K, V> {
    inner: std::slice::Iter<'a, (K, V)>,
}

impl<K, V> Clone for SortedVecIter<'_, K, V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<'a, K, V> Iterator for SortedVecIter<'a, K, V> {
    type Item = (&'a K, &'a V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(k, v)| (k, v))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<'a, K, V> DoubleEndedIterator for SortedVecIter<'a, K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(k, v)| (k, v))
    }
}

impl<K, V> ExactSizeIterator for SortedVecIter<'_, K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for SortedVecIter<'_, K, V> {}

pub struct SortedVecIterMut<'a, K, V> {
    inner: std::slice::IterMut<'a, (K, V)>,
}

impl<'a, K, V> Iterator for SortedVecIterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(k, v)| (&*k, v))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<'a, K, V> DoubleEndedIterator for SortedVecIterMut<'a, K, V> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner.next_back().map(|(k, v)| (&*k, v))
    }
}

impl<K, V> ExactSizeIterator for SortedVecIterMut<'_, K, V> {
    #[inline]
    fn len(&self) -> usize {
        self.inner.len()
    }
}

impl<K, V> FusedIterator for SortedVecIterMut<'_, K, V> {}

impl<K, V> IntoIterator for SortedVecMap<K, V> {
    type Item = (K, V);
    type IntoIter = std::vec::IntoIter<(K, V)>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, K, V> IntoIterator for &'a SortedVecMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = SortedVecIter<'a, K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V> IntoIterator for &'a mut SortedVecMap<K, V> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = SortedVecIterMut<'a, K, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

/// Contiguous sorted set stored as `Vec<K>` ordered by `K`.
///
/// Use [`SortedVecSet::from_unsorted_vec`] for O(N log N) build-once sets, or
/// incremental `insert`/`remove` ONLY on small bounded sets. Unbounded mutable
/// sets must use [`CompactSet`] or [`EncodedSet`].
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SortedVecSet<K> {
    entries: Vec<K>,
}

impl<K> SortedVecSet<K> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[inline]
    pub fn iter(&self) -> std::slice::Iter<'_, K> {
        self.entries.iter()
    }

    #[inline]
    pub fn first(&self) -> Option<&K> {
        self.entries.first()
    }

    #[inline]
    pub fn last(&self) -> Option<&K> {
        self.entries.last()
    }

    pub fn retain<F>(&mut self, f: F)
    where
        F: FnMut(&K) -> bool,
    {
        self.entries.retain(f);
    }
}

impl<K: Ord> SortedVecSet<K> {
    pub fn from_unsorted_vec(mut entries: Vec<K>) -> Self {
        crate::compact_sort::sort_unstable(&mut entries);
        entries.dedup();
        Self { entries }
    }

    #[inline]
    fn search<Q>(&self, value: &Q) -> Result<usize, usize>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.entries.binary_search_by(|k| k.borrow().cmp(value))
    }

    #[inline]
    pub fn contains<Q>(&self, value: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.search(value).is_ok()
    }

    pub fn insert(&mut self, value: K) -> bool {
        match self.search(&value) {
            Ok(_) => false,
            Err(idx) => {
                self.entries.insert(idx, value);
                true
            }
        }
    }

    pub fn remove<Q>(&mut self, value: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        match self.search(value) {
            Ok(idx) => {
                self.entries.remove(idx);
                true
            }
            Err(_) => false,
        }
    }
}

impl<K> Default for SortedVecSet<K> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K: fmt::Debug> fmt::Debug for SortedVecSet<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl<K: Ord> FromIterator<K> for SortedVecSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        Self::from_unsorted_vec(iter.into_iter().collect())
    }
}

impl<K> IntoIterator for SortedVecSet<K> {
    type Item = K;
    type IntoIter = std::vec::IntoIter<K>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl<'a, K> IntoIterator for &'a SortedVecSet<K> {
    type Item = &'a K;
    type IntoIter = std::slice::Iter<'a, K>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn compact_map_stress_matches_btreemap() {
        let mut compact = CompactMap::new();
        let mut reference = BTreeMap::new();
        let mut rng: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        for step in 0..1000u32 {
            let key = next() % 128;
            match next() % 7 {
                0 | 1 => assert_eq!(compact.insert(key, step), reference.insert(key, step)),
                2 => assert_eq!(compact.remove(&key), reference.remove(&key)),
                3 => {
                    assert_eq!(compact.get(&key), reference.get(&key));
                    if let (Some(c), Some(r)) = (compact.get_mut(&key), reference.get_mut(&key)) {
                        *c = c.wrapping_add(1);
                        *r = r.wrapping_add(1);
                    }
                }
                4 => {
                    *compact.get_or_insert(key, 0).unwrap() += 3;
                    *reference.entry(key).or_insert(0) += 3;
                }
                5 => {
                    assert_eq!(compact.pop_first(), reference.pop_first());
                }
                _ => {
                    if step % 31 == 0 {
                        let m = (next() % 3) as u32;
                        compact.retain(|_, v| *v % 3 != m);
                        reference.retain(|_, v| *v % 3 != m);
                    }
                }
            }
            assert_eq!(compact.len(), reference.len());
            if step % 25 == 0 {
                let c_all: Vec<_> = compact.iter().map(|(&k, &v)| (k, v)).collect();
                let r_all: Vec<_> = reference.iter().map(|(&k, &v)| (k, v)).collect();
                assert_eq!(c_all, r_all);
            }
        }

        // Verify for_each_mut visits in sorted order and mutates every entry.
        let mut visited_keys = Vec::new();
        compact.for_each_mut(|&k, v| {
            visited_keys.push(k);
            *v = v.wrapping_add(10);
        });
        for v in reference.values_mut() {
            *v = v.wrapping_add(10);
        }
        assert_eq!(visited_keys, reference.keys().copied().collect::<Vec<_>>());
        assert_eq!(
            compact.into_iter().collect::<Vec<_>>(),
            reference.into_iter().collect::<Vec<_>>()
        );
    }

    #[test]
    fn compact_set_matches_btreeset() {
        let mut compact = CompactSet::new();
        let mut reference = BTreeSet::new();
        for x in [9u64, 2, 7, 2, 0, 5, 9, 1] {
            assert_eq!(compact.insert(x), reference.insert(x));
        }
        assert_eq!(compact.first(), reference.first());
        assert_eq!(compact.last(), reference.last());
        assert_eq!(compact.remove(&5), reference.remove(&5));
        assert_eq!(compact.remove(&5), reference.remove(&5));
        compact.retain(|&v| v % 2 == 1);
        reference.retain(|&v| v % 2 == 1);
        assert_eq!(
            compact.into_iter().collect::<Vec<_>>(),
            reference.into_iter().collect::<Vec<_>>()
        );
    }

    fn assert_encoded_key_order_and_roundtrip<K: EncodedKey + fmt::Debug>(keys: &[K]) {
        for &a in keys {
            assert_eq!(K::from_raw(a.to_raw()), a);
            for &b in keys {
                assert_eq!(a.cmp(&b), a.to_raw().cmp(&b.to_raw()), "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn encoded_keys_preserve_order_and_roundtrip() {
        assert_encoded_key_order_and_roundtrip(&[
            None,
            Some(0u32),
            Some(1),
            Some(u32::MAX - 1),
            Some(u32::MAX),
        ]);
        assert_encoded_key_order_and_roundtrip(&[
            (None, 0u16),
            (None, u16::MAX),
            (Some(0u32), 0),
            (Some(0), u16::MAX),
            (Some(u32::MAX), 0),
            (Some(u32::MAX), u16::MAX),
        ]);
        assert_encoded_key_order_and_roundtrip(&[
            (ObjectId(0), ElementId(0)),
            (ObjectId(0), ElementId(u32::MAX)),
            (ObjectId(1), ElementId(0)),
            (ObjectId(u32::MAX), ElementId(u32::MAX)),
        ]);
        assert_encoded_key_order_and_roundtrip(&[
            (ObjectId(0), None),
            (ObjectId(0), Some(ObjectId(0))),
            (ObjectId(0), Some(ObjectId(u32::MAX))),
            (ObjectId(1), None),
        ]);
        assert_encoded_key_order_and_roundtrip(&[
            (None, 0usize),
            (None, 5),
            (Some(0u32), 0),
            (Some(0), 5),
            (Some(u32::MAX), usize::MAX),
        ]);
        assert_encoded_key_order_and_roundtrip(&[
            (0u32, 0u32, 0u16),
            (0, 0, u16::MAX),
            (0, u32::MAX, 0),
            (1, 0, 0),
            (u32::MAX, u32::MAX, u16::MAX),
        ]);
        assert_encoded_key_order_and_roundtrip(&[
            (None, ElementId(0), 0u32),
            (None, ElementId(u32::MAX), u32::MAX),
            (Some(0u32), ElementId(0), 0),
            (Some(u32::MAX), ElementId(u32::MAX), u32::MAX),
        ]);
    }

    #[test]
    fn sorted_vec_map_and_set_from_unsorted_preserve_order_and_last_dup() {
        let map = SortedVecMap::from_unsorted_vec(vec![
            ("c", 1),
            ("a", 2),
            ("b", 3),
            ("a", 20),
            ("c", 10),
        ]);
        assert_eq!(
            map.into_iter().collect::<Vec<_>>(),
            vec![("a", 20), ("b", 3), ("c", 10)]
        );

        let set = SortedVecSet::from_unsorted_vec(vec![3u32, 1, 2, 1, 3]);
        assert_eq!(set.into_iter().collect::<Vec<_>>(), vec![1, 2, 3]);
    }

    #[test]
    fn compact_map_is_pointer_sized_for_small_stack_footprint() {
        assert_eq!(
            std::mem::size_of::<CompactMap<u64, String>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<EncodedMap<ElementId, Vec<u64>>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<EncodedMap<(Option<u32>, u32), String>>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<EncodedSet<(Option<u32>, u32)>>(),
            std::mem::size_of::<usize>()
        );
    }

    #[test]
    fn encoded_pair_map_and_set_match_btree_semantics() {
        let mut map: EncodedMap<(Option<u32>, u32), String> = EncodedMap::new();
        let mut ref_map: BTreeMap<(Option<u32>, u32), String> = BTreeMap::new();

        let keys = [
            (Some(2), 10),
            (None, 5),
            (Some(0), 1),
            (Some(2), 3),
            (None, 0),
            (Some(2), 10), // overwrite
            (Some(1), 7),
            (Some(1), 2),
            (Some(1), 9),
        ];
        for (i, k) in keys.iter().copied().enumerate() {
            assert_eq!(
                map.insert(k, format!("v{i}")),
                ref_map.insert(k, format!("v{i}"))
            );
        }
        assert_eq!(map.len(), ref_map.len());
        assert_eq!(
            map.first_key_value().map(|(k, v)| (k, v.clone())),
            ref_map.first_key_value().map(|(&k, v)| (k, v.clone()))
        );
        assert_eq!(
            map.last_key_value().map(|(k, v)| (k, v.clone())),
            ref_map.last_key_value().map(|(&k, v)| (k, v.clone()))
        );
        assert_eq!(
            map.iter().map(|(k, v)| (k, v.clone())).collect::<Vec<_>>(),
            ref_map
                .iter()
                .map(|(&k, v)| (k, v.clone()))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            map.iter()
                .rev()
                .map(|(k, v)| (k, v.clone()))
                .collect::<Vec<_>>(),
            ref_map
                .iter()
                .rev()
                .map(|(&k, v)| (k, v.clone()))
                .collect::<Vec<_>>()
        );

        // Interleaved double-ended iteration on both single-bucket and multi-bucket maps.
        let mut single: EncodedMap<(Option<u32>, u32), u32> = EncodedMap::new();
        for lo in [1, 2, 3, 4, 5] {
            single.insert((Some(7), lo), lo * 10);
        }
        let mut it = single.iter();
        assert_eq!(it.len(), 5);
        assert_eq!(it.next(), Some(((Some(7), 1), &10)));
        assert_eq!(it.next_back(), Some(((Some(7), 5), &50)));
        assert_eq!(it.len(), 3);
        assert_eq!(it.next(), Some(((Some(7), 2), &20)));
        assert_eq!(it.next_back(), Some(((Some(7), 4), &40)));
        assert_eq!(it.next(), Some(((Some(7), 3), &30)));
        assert_eq!(it.next_back(), None);
        assert_eq!(it.next(), None);

        let mut into_it = single.clone().into_iter();
        assert_eq!(into_it.next_back(), Some(((Some(7), 5), 50)));
        assert_eq!(into_it.next(), Some(((Some(7), 1), 10)));
        assert_eq!(into_it.len(), 3);
        assert_eq!(
            into_it.collect::<Vec<_>>(),
            vec![((Some(7), 2), 20), ((Some(7), 3), 30), ((Some(7), 4), 40)]
        );

        // Removal emptying an outer bucket and recycling it on reinsert.
        assert_eq!(map.remove(&(Some(0), 1)), ref_map.remove(&(Some(0), 1)));
        assert_eq!(map.remove(&(Some(0), 1)), None);
        assert_eq!(map.pop_first(), ref_map.pop_first());
        assert_eq!(map.pop_last(), ref_map.pop_last());
        map.retain(|k, _| k.1 % 2 == 1);
        ref_map.retain(|k, _| k.1 % 2 == 1);
        assert_eq!(map.len(), ref_map.len());
        assert_eq!(
            map.get_or_insert_with((Some(0), 42), || "fresh".to_owned())
                .cloned(),
            Some("fresh".to_owned())
        );
        ref_map.insert((Some(0), 42), "fresh".to_owned());
        assert_eq!(
            map.clone().into_iter().collect::<Vec<_>>(),
            ref_map.clone().into_iter().collect::<Vec<_>>()
        );

        // EncodedSet over (u64, u64)
        let mut set: EncodedSet<(Option<u32>, u32)> = ref_map.keys().copied().collect();
        assert_eq!(set.len(), ref_map.len());
        assert_eq!(set.first(), ref_map.keys().next().copied());
        assert_eq!(set.last(), ref_map.keys().next_back().copied());
        assert!(!set.insert((Some(0), 42)));
        assert!(set.insert((Some(9), 9)));
        assert!(set.remove(&(Some(9), 9)));
        assert_eq!(
            set.into_iter().collect::<Vec<_>>(),
            ref_map.keys().copied().collect::<Vec<_>>()
        );
    }

    #[test]
    fn encoded_pair_retain_unwind_preserves_len_and_iterator_invariants() {
        // Case 1: panic on a later entry in the same outer bucket after dropping
        // the earlier entry (tests inner-bucket unwind reconciliation).
        let mut map: EncodedMap<(Option<u32>, u32), u32> = EncodedMap::new();
        map.insert((Some(1), 1), 10);
        map.insert((Some(1), 2), 20);
        map.insert((Some(2), 1), 30);
        map.insert((Some(2), 2), 40);
        map.insert((Some(3), 1), 50);

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            map.retain(|k, _| match k {
                (Some(1), 1) => false,
                (Some(1), 2) => false,
                (Some(2), 1) => false,
                (Some(2), 2) => panic!("boom during retain"),
                _ => true,
            });
        }));
        assert!(panicked.is_err());

        // `len()`, `is_empty()`, `iter().len()`, `first_key_value()`, and `last_key_value()`
        // must all agree with the actual surviving entries after unwind.
        let collected: Vec<((Option<u32>, u32), u32)> =
            map.iter().map(|(k, &v)| (k, v)).collect();
        assert_eq!(map.len(), collected.len());
        assert_eq!(map.is_empty(), collected.is_empty());
        assert_eq!(map.iter().len(), collected.len());
        assert_eq!(
            map.first_key_value().map(|(k, &v)| (k, v)),
            collected.first().copied()
        );
        assert_eq!(
            map.last_key_value().map(|(k, &v)| (k, v)),
            collected.last().copied()
        );
        // The dropped entries must be gone and the untouched outer bucket must remain.
        assert!(!map.contains_key(&(Some(1), 1)));
        assert!(!map.contains_key(&(Some(1), 2)));
        assert!(!map.contains_key(&(Some(2), 1)));
        assert_eq!(map.get(&(Some(3), 1)), Some(&50));

        // Case 2: removing every entry before panicking on the last entry leaves
        // no dangling empty outer buckets.
        let mut set: EncodedSet<(Option<u32>, u32)> = EncodedSet::new();
        set.insert((Some(9), 1));
        set.insert((Some(9), 2));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            set.retain(|k| {
                if k == (Some(9), 1) {
                    false
                } else {
                    panic!("boom in set retain")
                }
            });
        }));
        assert!(panicked.is_err());
        let surviving: Vec<_> = set.iter().collect();
        assert_eq!(set.len(), surviving.len());
        assert_eq!(set.is_empty(), surviving.is_empty());
        assert_eq!(set.iter().len(), surviving.len());
        assert_eq!(set.first(), surviving.first().copied());
        assert_eq!(set.last(), surviving.last().copied());
    }
}
