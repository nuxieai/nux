//! How much one read may allocate from a file.
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use super::error::ReadError;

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
const PER_VALUE: usize = 16;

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
    pub fn charge(&self, bytes: Option<usize>) -> Result<(), ReadError> {
        let remaining = bytes
            .and_then(|bytes| self.remaining.get().checked_sub(bytes))
            .ok_or(ReadError::TooLarge)?;
        self.remaining.set(remaining);
        Ok(())
    }

    /// Counts `count` values of `T`.
    pub fn charge_for<T>(&self, count: usize) -> Result<(), ReadError> {
        self.charge(count.checked_mul(size_of::<T>()))
    }

    /// An empty vector with room for `capacity` values, counted first.
    pub fn vec<T>(&self, capacity: usize) -> Result<Vec<T>, ReadError> {
        self.charge_for::<T>(capacity)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(capacity)
            .map_err(|_| ReadError::TooLarge)?;
        Ok(values)
    }

    /// Runs `parse`, counting every `List` and `Map` it fills; `TooLarge`
    /// when one would pass the budget.
    pub fn parsing<T>(&self, parse: impl FnOnce() -> T) -> Result<T, ReadError> {
        let scope = Scope {
            budget: self,
            outer: PARSE.replace(Parse::Running {
                remaining: self.remaining.get(),
            }),
        };
        let parsed = parse();
        let exhausted = matches!(PARSE.get(), Parse::Exhausted);
        drop(scope);
        if exhausted {
            Err(ReadError::TooLarge)
        } else {
            Ok(parsed)
        }
    }

    #[cfg(test)]
    pub fn remaining(&self) -> usize {
        self.remaining.get()
    }
}

thread_local! {
    /// The budget of the parse running on this thread. serde's derives pass
    /// nothing down to the lists they fill, so `List` and `Map` find it here.
    static PARSE: Cell<Parse> = const { Cell::new(Parse::Idle) };
}

#[derive(Clone, Copy)]
enum Parse {
    /// No parse is counted: a test building a description by hand.
    Idle,
    Running {
        remaining: usize,
    },
    /// A list or map passed the budget, and the parse is failing for it.
    Exhausted,
}

/// Puts the parse state back, and what is left into the budget, however
/// the parse ends.
struct Scope<'a> {
    budget: &'a Budget,
    outer: Parse,
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        let remaining = match PARSE.replace(self.outer) {
            Parse::Running { remaining } => remaining,
            Parse::Idle | Parse::Exhausted => 0,
        };
        self.budget.remaining.set(remaining);
    }
}

fn charge_parse<E: de::Error>(bytes: Option<usize>) -> Result<(), E> {
    let state = match PARSE.get() {
        Parse::Idle => return Ok(()),
        Parse::Running { remaining } => bytes
            .and_then(|bytes| remaining.checked_sub(bytes))
            .map_or(Parse::Exhausted, |remaining| Parse::Running { remaining }),
        Parse::Exhausted => Parse::Exhausted,
    };
    PARSE.set(state);
    match state {
        Parse::Exhausted => Err(E::custom(
            "the description holds more than the editor reads",
        )),
        _ => Ok(()),
    }
}

/// A JSON array, counted as its vector grows.
#[derive(Debug)]
pub(super) struct List<T>(Vec<T>);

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

impl<'de, T: Deserialize<'de>> Deserialize<'de> for List<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ListVisitor<T> {
            type Value = List<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an array")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<List<T>, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element()? {
                    if values.len() == values.capacity() {
                        let more = values.capacity().max(4);
                        charge_parse(more.checked_mul(size_of::<T>() + PER_VALUE))?;
                        values.reserve_exact(more);
                    }
                    values.push(value);
                }
                Ok(List(values))
            }
        }

        deserializer.deserialize_seq(ListVisitor(PhantomData))
    }
}

/// A JSON object by key, counted entry by entry.
///
/// Backed by the concrete `BTreeMap<String, u32>` key index + dense `Vec<V>`
/// value storage so `Map<usize>` and `Map<Box<RawValue>>` share one B-tree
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

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Map<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapVisitor<V>(PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapVisitor<V> {
            type Value = Map<V>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Map<V>, A::Error> {
                let mut index = BTreeMap::new();
                let mut values = Vec::new();
                while let Some((key, value)) = entries.next_entry::<String, V>()? {
                    // Charge both the BTreeMap<String, u32> index (nodes at least half
                    // full) and the dense Vec<V> value slot (up to 2x amortized capacity).
                    charge_parse(Some(
                        2 * (size_of::<(String, u32)>() + size_of::<V>()) + PER_VALUE,
                    ))?;
                    if let Some(&slot) = index.get(&key) {
                        if let Some(existing) = values.get_mut(slot as usize) {
                            *existing = value;
                        }
                    } else {
                        let slot = u32::try_from(values.len()).map_err(serde::de::Error::custom)?;
                        values.push(value);
                        index.insert(key, slot);
                    }
                }
                Ok(Map { index, values })
            }
        }

        deserializer.deserialize_map(MapVisitor(PhantomData))
    }
}
