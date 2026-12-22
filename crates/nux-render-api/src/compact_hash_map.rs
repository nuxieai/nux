//! Minimal monomorphization-collapsed hash maps and sets backed by concrete
//! `HashMap<u64, u32>` and `HashMap<String, u32>` key indexes.
//!
//! Sharing these concrete `HashMap` types across crates lets fat LTO
//! deduplicate `hashbrown::RawTable` machinery workspace-wide with zero
//! `unsafe` code, pointer-sized inline footprint when empty, and O(1) ops.

use std::collections::{HashMap, hash_map};
use std::marker::PhantomData;

pub trait CompactU64Key: Copy {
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

#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum SlotTarget {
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

pub struct StringMapIter<'a, V> {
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

#[doc(hidden)]
#[derive(Debug, Default)]
pub struct U64HashIndex(HashMap<u64, u32>);

#[allow(dead_code)]
impl U64HashIndex {
    #[inline]
    pub fn new() -> Self {
        Self(HashMap::new())
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline(never)]
    pub fn clear(&mut self) {
        self.0.clear();
    }

    #[inline(never)]
    pub fn reserve(&mut self, additional: usize) {
        self.0.reserve(additional);
    }

    #[inline(never)]
    pub fn get(&self, key: u64) -> Option<u32> {
        self.0.get(&key).copied()
    }

    #[inline(never)]
    pub fn insert(&mut self, key: u64, val: u32) -> Option<u32> {
        self.0.insert(key, val)
    }

    #[inline(never)]
    pub fn remove(&mut self, key: u64) -> Option<u32> {
        self.0.remove(&key)
    }

    #[inline(never)]
    pub fn get_slot(&self, key: u64) -> Option<usize> {
        usize::try_from(*self.0.get(&key)?).ok()
    }

    #[inline(never)]
    pub fn allocate_slot(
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
    pub fn release_slot(&mut self, free: &mut Vec<u32>, key: u64) -> Option<usize> {
        let slot = self.0.remove(&key)?;
        let idx = usize::try_from(slot).ok()?;
        free.push(slot);
        Some(idx)
    }

    #[inline(never)]
    pub fn reserve_slot(&mut self, key: u64, candidate_slot: u32) -> Result<u32, u32> {
        match self.0.entry(key) {
            hash_map::Entry::Occupied(occupied) => Ok(*occupied.get()),
            hash_map::Entry::Vacant(vacant) => {
                vacant.insert(candidate_slot);
                Err(candidate_slot)
            }
        }
    }

    #[inline(never)]
    pub fn retain_dyn(&mut self, keep: &mut dyn FnMut(u64, &mut u32) -> bool) {
        self.0.retain(|&k, slot| keep(k, slot));
    }

    #[inline(never)]
    pub fn for_each_dyn(&self, f: &mut dyn FnMut(u64, u32)) {
        for (&k, &slot) in &self.0 {
            f(k, slot);
        }
    }

    #[inline]
    pub fn iter(&self) -> hash_map::Iter<'_, u64, u32> {
        self.0.iter()
    }

    #[inline]
    pub fn keys(&self) -> hash_map::Keys<'_, u64, u32> {
        self.0.keys()
    }

    #[inline]
    pub fn values(&self) -> hash_map::Values<'_, u64, u32> {
        self.0.values()
    }

    #[inline]
    pub fn drain(&mut self) -> hash_map::Drain<'_, u64, u32> {
        self.0.drain()
    }
}

impl Clone for U64HashIndex {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[derive(Debug)]
struct CompactU64HashMapInner<V> {
    index: U64HashIndex,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<V> CompactU64HashMapInner<V> {
    #[inline]
    fn new() -> Self {
        Self {
            index: U64HashIndex::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }
}

#[derive(Debug)]
struct CompactU64RawHashMap<V> {
    inner: Option<Box<CompactU64HashMapInner<V>>>,
}

impl<V> Default for CompactU64RawHashMap<V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Clone> Clone for CompactU64RawHashMap<V> {
    fn clone(&self) -> Self {
        match self.inner.as_deref() {
            Some(inner) if !inner.index.is_empty() => Self {
                inner: Some(Box::new(CompactU64HashMapInner {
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
impl<V> CompactU64RawHashMap<V> {
    #[inline]
    const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut CompactU64HashMapInner<V> {
        self.inner
            .get_or_insert_with(|| Box::new(CompactU64HashMapInner::new()))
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
    fn get_or_insert_with<F: FnOnce() -> V>(&mut self, key: u64, make: F) -> Option<&mut V> {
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

    #[inline]
    fn values_mut(&mut self) -> std::iter::Flatten<std::slice::IterMut<'_, Option<V>>> {
        self.inner
            .as_deref_mut()
            .map_or(&mut [][..], |inner| inner.slots.as_mut_slice())
            .iter_mut()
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
pub struct CompactU64HashMap<K, V> {
    raw: CompactU64RawHashMap<V>,
    _key: PhantomData<K>,
}

impl<K, V> Default for CompactU64HashMap<K, V> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V: Clone> Clone for CompactU64HashMap<K, V> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            raw: self.raw.clone(),
            _key: PhantomData,
        }
    }
}

#[allow(dead_code)]
impl<K, V> CompactU64HashMap<K, V> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            raw: CompactU64RawHashMap::new(),
            _key: PhantomData,
        }
    }
}

#[allow(dead_code)]
impl<K: CompactU64Key, V> CompactU64HashMap<K, V> {
    #[inline]
    pub fn with_capacity(cap: usize) -> Self {
        let mut map = Self::new();
        map.reserve(cap);
        map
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
    pub fn reserve(&mut self, additional: usize) {
        self.raw.reserve(additional);
    }

    #[inline]
    pub fn contains_key(&self, key: &K) -> bool {
        self.raw.contains_key(key.to_u64())
    }

    #[inline]
    pub fn get(&self, key: &K) -> Option<&V> {
        self.raw.get(key.to_u64())
    }

    #[inline]
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.raw.get_mut(key.to_u64())
    }

    #[inline]
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.raw.insert(key.to_u64(), value)
    }

    #[inline]
    pub fn get_or_insert_with<F: FnOnce() -> V>(
        &mut self,
        key: K,
        make: F,
    ) -> Option<&mut V> {
        self.raw.get_or_insert_with(key.to_u64(), make)
    }

    #[inline]
    pub fn get_or_default(&mut self, key: K) -> Option<&mut V>
    where
        V: Default,
    {
        self.raw.get_or_insert_with(key.to_u64(), V::default)
    }

    #[inline]
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.raw.remove(key.to_u64())
    }

    #[inline]
    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(K, &mut V) -> bool,
    {
        self.raw.retain(|raw_k, v| f(K::from_u64(raw_k), v));
    }

    #[inline]
    pub fn for_each_mut<F>(&mut self, mut f: F)
    where
        F: FnMut(K, &mut V),
    {
        self.raw.for_each_mut(|raw_k, v| f(K::from_u64(raw_k), v));
    }

    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = (K, &V)> + '_ {
        self.raw.iter().map(|(raw_k, v)| (K::from_u64(raw_k), v))
    }

    #[inline]
    pub fn keys(&self) -> impl Iterator<Item = K> + '_ {
        self.raw.keys().map(K::from_u64)
    }

    #[inline]
    pub fn values(&self) -> impl Iterator<Item = &V> + '_ {
        self.raw.values()
    }

    #[inline]
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> + '_ {
        self.raw.values_mut()
    }

    #[inline]
    pub fn drain_pairs(&mut self) -> Vec<(K, V)> {
        self.raw
            .drain()
            .into_iter()
            .map(|(raw_k, v)| (K::from_u64(raw_k), v))
            .collect()
    }
}

impl<K: CompactU64Key, V: PartialEq> PartialEq for CompactU64HashMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        self.raw
            .iter()
            .all(|(raw_k, v)| other.raw.get(raw_k) == Some(v))
    }
}

impl<K: CompactU64Key, V: Eq> Eq for CompactU64HashMap<K, V> {}

impl<K: CompactU64Key, V> FromIterator<(K, V)> for CompactU64HashMap<K, V> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        let mut map = Self::new();
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}

#[derive(Debug)]
pub struct CompactU64HashSet<K> {
    inner: Option<Box<U64HashIndex>>,
    _key: PhantomData<K>,
}

impl<K> Default for CompactU64HashSet<K> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<K> Clone for CompactU64HashSet<K> {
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
impl<K> CompactU64HashSet<K> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            inner: None,
            _key: PhantomData,
        }
    }
}

#[allow(dead_code)]
impl<K: CompactU64Key> CompactU64HashSet<K> {
    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut U64HashIndex {
        self.inner
            .get_or_insert_with(|| Box::new(U64HashIndex::new()))
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, U64HashIndex::len)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
            .is_some_and(|inner| inner.get(key.to_u64()).is_some())
    }

    #[inline]
    pub fn insert(&mut self, key: K) -> bool {
        self.alloc_inner().reserve_slot(key.to_u64(), 0).is_err()
    }

    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(K) -> bool,
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        inner.retain_dyn(&mut |raw_k, _| f(K::from_u64(raw_k)));
    }
}

#[doc(hidden)]
#[derive(Debug, Default)]
pub struct StringHashIndex(HashMap<String, u32>);

#[allow(dead_code)]
impl StringHashIndex {
    #[inline]
    pub fn new() -> Self {
        Self(HashMap::new())
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline(never)]
    pub fn clear(&mut self) {
        self.0.clear();
    }

    #[inline(never)]
    pub fn reserve(&mut self, additional: usize) {
        self.0.reserve(additional);
    }

    #[inline(never)]
    pub fn get(&self, key: &str) -> Option<u32> {
        self.0.get(key).copied()
    }

    #[inline(never)]
    pub fn insert(&mut self, key: String, val: u32) -> Option<u32> {
        self.0.insert(key, val)
    }

    #[inline(never)]
    pub fn remove(&mut self, key: &str) -> Option<u32> {
        self.0.remove(key)
    }

    #[inline(never)]
    pub fn get_slot(&self, key: &str) -> Option<usize> {
        usize::try_from(*self.0.get(key)?).ok()
    }

    #[inline(never)]
    pub fn allocate_slot(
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
    pub fn release_slot(&mut self, free: &mut Vec<u32>, key: &str) -> Option<usize> {
        let slot = self.0.remove(key)?;
        let idx = usize::try_from(slot).ok()?;
        free.push(slot);
        Some(idx)
    }

    #[inline(never)]
    pub fn reserve_slot(&mut self, key: String, candidate_slot: u32) -> Result<u32, u32> {
        match self.0.entry(key) {
            hash_map::Entry::Occupied(occupied) => Ok(*occupied.get()),
            hash_map::Entry::Vacant(vacant) => {
                vacant.insert(candidate_slot);
                Err(candidate_slot)
            }
        }
    }

    #[inline(never)]
    pub fn retain_dyn(&mut self, keep: &mut dyn FnMut(&str, &mut u32) -> bool) {
        self.0.retain(|k, slot| keep(k.as_str(), slot));
    }

    #[inline(never)]
    pub fn for_each_dyn(&self, f: &mut dyn FnMut(&str, u32)) {
        for (k, &slot) in &self.0 {
            f(k.as_str(), slot);
        }
    }

    #[inline]
    pub fn iter(&self) -> hash_map::Iter<'_, String, u32> {
        self.0.iter()
    }

    #[inline]
    pub fn keys(&self) -> hash_map::Keys<'_, String, u32> {
        self.0.keys()
    }

    #[inline]
    pub fn values(&self) -> hash_map::Values<'_, String, u32> {
        self.0.values()
    }

    #[inline]
    pub fn drain(&mut self) -> hash_map::Drain<'_, String, u32> {
        self.0.drain()
    }
}

impl Clone for StringHashIndex {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self(self.0.clone())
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
pub struct CompactStringHashMap<V> {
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
    pub const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut CompactStringHashMapInner<V> {
        self.inner
            .get_or_insert_with(|| Box::new(CompactStringHashMapInner::new()))
    }

    #[inline]
    pub fn with_capacity(cap: usize) -> Self {
        let mut map = Self::new();
        map.reserve(cap);
        map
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

    pub fn reserve(&mut self, additional: usize) {
        if additional == 0 {
            return;
        }
        let inner = self.alloc_inner();
        inner.index.reserve(additional);
        inner.slots.reserve(additional);
    }

    #[inline]
    pub fn contains_key(&self, key: &str) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.index.get(key).is_some())
    }

    #[inline]
    pub fn get(&self, key: &str) -> Option<&V> {
        let inner = self.inner.as_deref()?;
        let idx = inner.index.get_slot(key)?;
        inner.slots.get(idx)?.as_ref()
    }

    #[inline]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        let inner = self.inner.as_deref_mut()?;
        let idx = inner.index.get_slot(key)?;
        inner.slots.get_mut(idx)?.as_mut()
    }

    pub fn insert(&mut self, key: String, value: V) -> Option<V> {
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
    pub fn get_or_insert_with<F: FnOnce() -> V>(&mut self, key: String, make: F) -> Option<&mut V> {
        if let Some(idx) = self.inner.as_deref().and_then(|i| i.index.get_slot(&key)) {
            return self.inner.as_deref_mut()?.slots.get_mut(idx)?.as_mut();
        }
        self.insert_at(key, make())
    }

    #[inline]
    pub fn get_or_default(&mut self, key: String) -> Option<&mut V>
    where
        V: Default,
    {
        self.get_or_insert_with(key, V::default)
    }

    pub fn remove(&mut self, key: &str) -> Option<V> {
        let inner = self.inner.as_deref_mut()?;
        let idx = inner.index.release_slot(&mut inner.free, key)?;
        inner.slots.get_mut(idx)?.take()
    }

    pub fn retain<F>(&mut self, mut f: F)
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

    pub fn for_each_mut<F>(&mut self, mut f: F)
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
    pub fn iter(&self) -> StringMapIter<'_, V> {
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
    pub fn keys(&self) -> impl Iterator<Item = &String> + '_ {
        StringKeysIter(self.inner.as_deref().map(|inner| inner.index.keys()))
    }

    #[inline]
    pub fn values(&self) -> impl Iterator<Item = &V> + '_ {
        self.inner
            .as_deref()
            .map_or(&[][..], |inner| inner.slots.as_slice())
            .iter()
            .flatten()
    }

    #[inline]
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> + '_ {
        self.inner
            .as_deref_mut()
            .map_or(&mut [][..], |inner| inner.slots.as_mut_slice())
            .iter_mut()
            .flatten()
    }

    pub fn drain_pairs(&mut self) -> Vec<(String, V)> {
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

impl<'a, V> IntoIterator for &'a CompactStringHashMap<V> {
    type Item = (&'a String, &'a V);
    type IntoIter = StringMapIter<'a, V>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<V: PartialEq> PartialEq for CompactStringHashMap<V> {
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        self.iter().all(|(k, v)| other.get(k.as_str()) == Some(v))
    }
}

impl<V: Eq> Eq for CompactStringHashMap<V> {}

impl<V> FromIterator<(String, V)> for CompactStringHashMap<V> {
    fn from_iter<T: IntoIterator<Item = (String, V)>>(iter: T) -> Self {
        let mut map = Self::new();
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}

#[derive(Debug, Default)]
pub struct CompactStringHashSet {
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
    pub const fn new() -> Self {
        Self { inner: None }
    }

    #[inline(never)]
    fn alloc_inner(&mut self) -> &mut StringHashIndex {
        self.inner
            .get_or_insert_with(|| Box::new(StringHashIndex::new()))
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.inner.as_deref().map_or(0, StringHashIndex::len)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn clear(&mut self) {
        if let Some(inner) = self.inner.as_deref_mut() {
            inner.clear();
        }
    }

    #[inline]
    pub fn contains(&self, key: &str) -> bool {
        self.inner
            .as_deref()
            .is_some_and(|inner| inner.get(key).is_some())
    }

    #[inline]
    pub fn insert(&mut self, key: String) -> bool {
        self.alloc_inner().reserve_slot(key, 0).is_err()
    }

    #[inline]
    pub fn remove(&mut self, key: &str) -> bool {
        self.inner
            .as_deref_mut()
            .is_some_and(|inner| inner.remove(key).is_some())
    }

    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&str) -> bool,
    {
        let Some(inner) = self.inner.as_deref_mut() else {
            return;
        };
        inner.retain_dyn(&mut |key, _| f(key));
    }

    #[inline]
    pub fn iter(&self) -> impl Iterator<Item = &String> + '_ {
        StringKeysIter(self.inner.as_deref().map(StringHashIndex::keys))
    }
}

struct SliceSlotBucket {
    first: (usize, usize),
    extra: Vec<(usize, usize)>,
}

/// Deduplicates borrowed byte slices by `(ptr, len)` using the shared
/// `CompactU64HashMap<u64, _>` index to avoid a separate `HashMap<(usize, usize), usize>`
/// monomorphization in GPU upload runners. Stores the first `(len, slot)` inline
/// so distinct buffer pointers incur zero extra heap allocations.
#[derive(Default)]
pub struct SliceSlotInterner<'a> {
    unique: Vec<&'a [u8]>,
    by_ptr: CompactU64HashMap<u64, SliceSlotBucket>,
}

#[allow(dead_code)]
impl<'a> SliceSlotInterner<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline(never)]
    pub fn intern(&mut self, bytes: &'a [u8]) -> usize {
        let ptr = bytes.as_ptr() as usize as u64;
        let len = bytes.len();
        if let Some(bucket) = self.by_ptr.get_mut(&ptr) {
            if bucket.first.0 == len {
                return bucket.first.1;
            }
            for &(existing_len, slot) in &bucket.extra {
                if existing_len == len {
                    return slot;
                }
            }
            let slot = self.unique.len();
            self.unique.push(bytes);
            bucket.extra.push((len, slot));
            slot
        } else {
            let slot = self.unique.len();
            self.unique.push(bytes);
            self.by_ptr.insert(
                ptr,
                SliceSlotBucket {
                    first: (len, slot),
                    extra: Vec::new(),
                },
            );
            slot
        }
    }

    pub fn into_unique(self) -> Vec<&'a [u8]> {
        self.unique
    }
}
