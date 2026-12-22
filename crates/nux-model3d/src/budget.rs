//! How much one read may allocate from a file.
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Deref;

use super::error::{ReadError, ReadResult};

/// Decoding widens what a file stores (8-bit indices become 32-bit), so
/// eight times the file's size covers any real model while refusing one
/// that asks for far more than it holds. A small file gets at least 64 MB.
const PER_FILE_BYTE: usize = 8;
const FLOOR: usize = 64 << 20;

/// Whatever the file's size, a read stops here. The editor runs in wasm32,
/// whose memory ends at 4 GB with the file, the stage's copies and the rest
/// of the editor inside it, and there a failed allocation aborts instead of
/// returning `TooLarge`. Half a gigabyte holds well over ten million
/// triangles, far past what a card draws.
const CEILING: usize = 512 << 20;

/// Counted for each value a JSON list or map holds beyond its own size: a
/// small heap block it may own, such as a name, and the allocator's
/// bookkeeping.
pub(super) const PER_VALUE: usize = 16;

/// A running total of what one read allocates, so no file can make the
/// reader allocate without limit. What the file stores can grow a long way:
/// `{}` in `nodes` is a whole node, and an accessor with no buffer view is
/// `count` zeros. So the reader counts the description's lists and maps as
/// they are parsed (`List` and `Map`), the model it builds from them, and
/// every array it decodes. The text the description holds, names and
/// extensions, is copied as it stands and counted once, by its length.
pub(super) struct Budget {
    remaining: Cell<usize>,
}

impl Budget {
    pub fn new(limit: usize) -> Self {
        Self {
            remaining: Cell::new(limit),
        }
    }

    /// The budget for reading a file of `bytes` bytes.
    pub fn for_file(bytes: usize) -> Self {
        Self::new(
            bytes
                .saturating_mul(PER_FILE_BYTE)
                .saturating_add(FLOOR)
                .min(CEILING),
        )
    }

    /// Counts `bytes` against the budget; `None` is an overflowed size.
    #[inline(never)]
    pub fn charge(&self, bytes: Option<usize>) -> ReadResult<()> {
        let Some(remaining) = bytes.and_then(|bytes| self.remaining.get().checked_sub(bytes)) else {
            return Err(ReadError::too_large());
        };
        self.remaining.set(remaining);
        Ok(())
    }

    /// Counts `count` values of `elem_size` bytes.
    #[inline(never)]
    pub fn charge_count(&self, count: usize, elem_size: usize) -> ReadResult<()> {
        self.charge(count.checked_mul(elem_size))
    }

    /// Counts `count` values of `T`.
    #[inline]
    pub fn charge_for<T>(&self, count: usize) -> ReadResult<()> {
        self.charge_count(count, size_of::<T>())
    }

    /// An empty vector with room for `capacity` values, counted first.
    pub fn vec<T>(&self, capacity: usize) -> ReadResult<Vec<T>> {
        self.charge_for::<T>(capacity)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(capacity)
            .map_err(|_| ReadError::too_large())?;
        Ok(values)
    }

    #[cfg(test)]
    pub fn remaining(&self) -> usize {
        self.remaining.get()
    }
}

/// A JSON array, counted as its vector grows.
#[derive(Debug)]
pub(super) struct List<T>(Vec<T>);

impl<T> List<T> {
    pub(super) fn from_vec(values: Vec<T>) -> Self {
        Self(values)
    }
}

impl<T> Default for List<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Deref for List<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'a, T> IntoIterator for &'a List<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// A JSON object by key, counted entry by entry.
///
/// Backed by the concrete `BTreeMap<String, u32>` key index + dense `Vec<V>`
/// value storage so `Map<usize>` and `Map<Box<str>>` share one B-tree
/// monomorphization instead of duplicating `BTreeMap<String, V>` per value type.
#[derive(Debug)]
pub(super) struct Map<V> {
    index: BTreeMap<String, u32>,
    values: Vec<V>,
}

impl<V> Default for Map<V> {
    fn default() -> Self {
        Self {
            index: BTreeMap::new(),
            values: Vec::new(),
        }
    }
}

impl<V> Map<V> {
    pub(super) fn insert(&mut self, key: String, value: V) -> ReadResult<()> {
        if let Some(&slot) = self.index.get(&key) {
            if let Some(existing) = self.values.get_mut(slot as usize) {
                *existing = value;
            }
            return Ok(());
        }
        let slot = u32::try_from(self.values.len()).map_err(|_| ReadError::too_large())?;
        self.values
            .try_reserve(1)
            .map_err(|_| ReadError::too_large())?;
        self.values.push(value);
        self.index.insert(key, slot);
        Ok(())
    }

    pub(super) fn contains_key(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }

    pub(super) fn get(&self, key: &str) -> Option<&V> {
        let &slot = self.index.get(key)?;
        self.values.get(slot as usize)
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &String> {
        self.index.keys()
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &V> {
        self.index
            .values()
            .filter_map(|&slot| self.values.get(slot as usize))
    }
}
