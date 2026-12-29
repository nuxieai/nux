//! Hash maps and sets whose order is never read.
//!
//! A hash map's order is its hasher's, and the standard hasher is seeded
//! differently for every map, so two compiles of one program that walk
//! one would charge, raise, keep or write different things. The rule is:
//! no walk of a hash map or set decides what is charged, raised, kept,
//! listed in a message or written into a plan. These types make it true
//! by construction: they look up, insert and remove, and give no way to
//! walk them but [`HashMap::into_sorted_by`], which puts the entries
//! in an order the caller names, total over their content, before anyone
//! reads them. Every map and set the compiler keeps is one of these.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::hash_map::{self, Entry};
use std::collections::hash_set;
use std::fmt;
use std::hash::Hash;

/// A map from keys to values, looked up by key, never walked in the
/// hasher's order.
#[derive(Clone)]
pub(crate) struct HashMap<K, V>(hash_map::HashMap<K, V>);

impl<K, V> Default for HashMap<K, V> {
    fn default() -> Self {
        Self(hash_map::HashMap::default())
    }
}

impl<K, V> fmt::Debug for HashMap<K, V> {
    /// How many entries it holds, and nothing in the hasher's order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HashMap({} entries)", self.0.len())
    }
}

impl<K: Hash + Eq, V> HashMap<K, V> {
    pub(crate) fn new() -> Self {
        Self(hash_map::HashMap::new())
    }

    pub(crate) fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.0.get(key)
    }

    pub(crate) fn get_mut<Q>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.0.get_mut(key)
    }

    pub(crate) fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.0.contains_key(key)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.0.insert(key, value)
    }

    pub(crate) fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.0.remove(key)
    }

    pub(crate) fn entry(&mut self, key: K) -> Entry<'_, K, V> {
        self.0.entry(key)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Its entries, in the order of `order`, which must tell any two
    /// entries apart (comparing their keys last makes sure of that). The
    /// one way to walk a map. The caller charges the walk; sorting is the
    /// caller's work too.
    pub(crate) fn into_sorted_by(self, mut order: impl FnMut(&(K, V), &(K, V)) -> Ordering) -> Vec<(K, V)> {
        let mut entries: Vec<(K, V)> = self.0.into_iter().collect(); // unmetered: put in the order of `order` before it is read
        entries.sort_by(&mut order); // unmetered: as above
        entries
    }
}

impl<K: Hash + Eq, V> FromIterator<(K, V)> for HashMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Self(iter.into_iter().collect()) // unmetered: whatever builds it charges
    }
}

impl<K: Hash + Eq, V> Extend<(K, V)> for HashMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        self.0.extend(iter); // unmetered: as above
    }
}

/// A set, asked whether it holds a value, never walked in the hasher's
/// order.
#[derive(Clone)]
pub(crate) struct HashSet<T>(hash_set::HashSet<T>);

impl<T> Default for HashSet<T> {
    fn default() -> Self {
        Self(hash_set::HashSet::default())
    }
}

impl<T> fmt::Debug for HashSet<T> {
    /// How many it holds, and nothing in the hasher's order.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HashSet({} values)", self.0.len())
    }
}

impl<T: Hash + Eq> HashSet<T> {
    pub(crate) fn new() -> Self {
        Self(hash_set::HashSet::new())
    }

    pub(crate) fn contains<Q>(&self, value: &Q) -> bool
    where
        T: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.0.contains(value)
    }

    pub(crate) fn insert(&mut self, value: T) -> bool {
        self.0.insert(value)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<T: Hash + Eq> FromIterator<T> for HashSet<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self(iter.into_iter().collect()) // unmetered: whatever builds it charges
    }
}

impl<T: Hash + Eq> Extend<T> for HashSet<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        self.0.extend(iter); // unmetered: as above
    }
}

#[cfg(test)]
mod tests {
    use super::HashMap;

    /// Whatever the hasher's seed, the entries come out in the order named.
    #[test]
    fn entries_come_out_in_the_order_named() {
        for _ in 0..64 {
            let map: HashMap<String, usize> = (0..50).map(|i| (format!("k{i}"), 50 - i)).collect();
            let sorted: Vec<usize> = map.into_sorted_by(|a, b| a.0.cmp(&b.0)).into_iter().map(|(_, value)| value).collect();
            let mut keys: Vec<String> = (0..50).map(|i| format!("k{i}")).collect();
            keys.sort();
            let want: Vec<usize> = keys.iter().map(|key| key.strip_prefix('k').and_then(|i| i.parse::<usize>().ok()).map_or(0, |i| 50 - i)).collect();
            assert_eq!(sorted, want);
        }
    }
}
