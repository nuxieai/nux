//! Tables (plan decision D4).
//!
//! The array part is ported from C++ Luau exactly, because eleven
//! conformance sites pin it: `computesizes`, `adjustasize` with `aextra`,
//! the `sizearray+1` rehash trigger, `resizearray` for `SETLIST`,
//! `luaH_getn`'s last-slot fast path and binary search. The `aboundary`
//! cache is left out (D4 showed it unobservable).
//!
//! The hash part is C++'s chained scatter table with Brent's variation
//! (`luaH_newkey`, `getfreepos`) on indices: `next` is a signed offset to
//! the next node of the chain. Keys of value types (strings, numbers,
//! integers, booleans, vectors) hash as in C++ and every path that sizes or
//! fills the hash part places nodes as C++ does, so `pairs` visits them in
//! C++'s order (docs/luau-safe-vm-pairs-order.md). Object keys hash by
//! address in C++, an order no content can reproduce; here they hash their
//! arena id. A deleted key keeps its node with a nil value, so `next`
//! accepts it as a cursor, and deletion never moves an entry.
//!
//! Every access is panic-free: positions come from masking or checked
//! `get`, and the unreachable branches return the absent answer.
//!
//! The table library (`libs/table.rs`) builds on `new`, `resize_array`,
//! `len`, `next_from`, `clear` and `max_number_key` here.

use std::cell::Cell;
use std::sync::atomic::{AtomicU16, Ordering};

use crate::budget::Budget;
use crate::value::{StrId, TableId, Value};

const MAXBITS: usize = 26;
/// Largest array or hash part (C++ `MAXSIZE`).
pub(crate) const MAXSIZE: usize = 1 << MAXBITS;

#[derive(Clone, Copy, Default)]
pub(crate) struct Node {
    pub(crate) key: Value,
    pub(crate) val: Value,
    /// Offset to the next node of this chain, 0 at the end.
    next: i32,
    /// C++ `LUA_TDEADKEY`: the collector found this node empty with a
    /// collectable key (`removeentry`). Lookups pass it by, so storing the
    /// key again takes a free node, as in C++; `next` still accepts the key
    /// as a cursor. Only a new key written into the node clears it.
    dead: bool,
}

const ABOUNDARY_INVALID: u32 = u32::MAX;
const TM_SLOT_NONE: u16 = u16::MAX;

/// Negative metamethod cache bits (`Table::tm_flags`). A set bit guarantees
/// that the corresponding metamethod key is absent (or nil/dead) in `nodes`.
pub(crate) const TM_FLAG_INDEX: u8 = 1 << 0;
pub(crate) const TM_FLAG_NEWINDEX: u8 = 1 << 1;
pub(crate) const TM_FLAG_NAMECALL: u8 = 1 << 2;
pub(crate) const TM_FLAG_TOSTRING: u8 = 1 << 3;

#[derive(Clone)]
pub(crate) struct Table {
    /// Private, with `nodes`: the parts grow only through the methods that
    /// take a `Budget` (budget.rs, rule 2). `array_mut` lends a slice,
    /// which cannot grow.
    array: Vec<Value>,
    nodes: Box<[Node]>,
    pub(crate) meta: Option<TableId>,
    /// C++ `lastfree`: every node at or above it has been handed out.
    /// Fits in `u32` because `MAXSIZE == 1 << 26`.
    lastfree: u32,
    /// Exact dense-prefix length (`array[0..ab]` all non-nil and `array[ab..]`
    /// all nil), or `ABOUNDARY_INVALID` once any hole or sparse element has
    /// been written. Fits in existing struct padding beside `readonly`/`safeenv`.
    aboundary: u32,
    /// Cached node index of `"__index"` when this table is used as a metatable
    /// (`TM_SLOT_NONE` when unpopulated). Always verified on hit.
    tm_index_slot: Cell<u16>,
    /// Negative cache of absent metamethods (`TM_FLAG_*`), cleared on any
    /// string-key write to `nodes`.
    tm_flags: Cell<u8>,
    pub(crate) readonly: bool,
    /// C++ `safeenv`: imports and builtin fast paths may assume the
    /// environment's library functions are the original ones.
    pub(crate) safeenv: bool,
    /// Conservative flag: false guarantees `array` holds zero collectable
    /// references (`Value::is_collectable`), so `Table::trace` skips the
    /// array scan in O(1) and `copy_table_array_slice` can skip barriers.
    pub(crate) has_gc_array: bool,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(core::mem::size_of::<Table>() == 64);

impl Default for Table {
    fn default() -> Table {
        Table {
            array: Vec::new(),
            nodes: Box::default(),
            meta: None,
            lastfree: 0,
            aboundary: 0,
            tm_index_slot: Cell::new(TM_SLOT_NONE),
            tm_flags: Cell::new(0),
            readonly: false,
            safeenv: false,
            has_gc_array: false,
        }
    }
}

/// Why a raw store failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableError {
    NilIndex,
    NanIndex,
    /// A vector key with a NaN component (`luaH_newkey`).
    VectorNanIndex,
    /// The table would exceed `MAXSIZE`.
    Overflow,
    /// The growth would pass the memory budget.
    Memory,
}

/// The splitmix64 finalizer, for object keys only (see [`hash_value`]).
#[inline]
fn mix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// C++ `hashstr`: the string's Luau hash, carried in its handle.
#[inline]
fn hash_str(id: StrId) -> usize {
    id.hash as usize
}

/// The hash C++ `mainposition` uses for `key`, before the reducer. Every
/// C++ reducer here is `lmod(h, sizenode)`, a mask of the low bits
/// (`hashpow2`, and the same mask in `hashnum`, `hashint`, `hashvec`), so
/// [`Table::main_position`] applies one mask to every type.
///
/// Strings, numbers, integers, booleans and vectors hash as in C++, so
/// `pairs` over them visits keys in C++'s order. Objects hash by address
/// in C++, which no content can depend on; here they hash their arena id.
/// Light userdata keeps this crate's hash too (the design leaves it).
#[inline]
fn hash_value(key: Value) -> usize {
    match key {
        Value::String(id) => hash_str(id),
        Value::Number(n) => hash_num(n),
        // C++ `hashint` exactly: lookups compare integer keys as doubles
        // (`raw_eq`), so whether two integers equal as doubles find each
        // other depends on this hash, as it does upstream.
        Value::Integer(i) => hash_int(i),
        // C++ `hashboolean`: the boolean itself.
        Value::Boolean(b) => usize::from(b),
        Value::Vector(v) => hash_vec(v),
        Value::Table(id) => mix(u64::from(id.0) | (1 << 40)) as usize,
        Value::Function(id) => mix(u64::from(id.0) | (2 << 40)) as usize,
        Value::UpRef(id) => mix(u64::from(id.0) | (5 << 40)) as usize,
        Value::Thread(id) => mix(u64::from(id.0) | (6 << 40)) as usize,
        Value::Buffer(id) => mix(u64::from(id.0) | (7 << 40)) as usize,
        Value::Userdata(id) => mix(u64::from(id.0) | (8 << 40)) as usize,
        Value::LightUserdata(p, tag) => mix(p ^ (u64::from(tag) << 56)) as usize,
        Value::Nil => 0,
    }
}

/// The MurmurHash64B finalizer's low half, over the two 32-bit halves of a
/// 64-bit word (C++ `hashnum` and `hashint` share it).
#[inline]
fn murmur64b_low(mut h1: u32, mut h2: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    h1 ^= h2 >> 18;
    h1 = h1.wrapping_mul(M);
    h2 ^= h1 >> 22;
    h2 = h2.wrapping_mul(M);
    h1 ^= h2 >> 17;
    h1 = h1.wrapping_mul(M);
    h2 ^= h1 >> 19;
    h2.wrapping_mul(M)
}

/// C++ `hashnum`: the sign bit masked out, so `-0` and `0` (and every
/// `x`, `-x` pair) share a hash.
#[inline]
fn hash_num(n: f64) -> usize {
    let bits = n.to_bits();
    murmur64b_low(bits as u32, ((bits >> 32) as u32) & 0x7fff_ffff) as usize
}

/// C++ `hashint`.
#[inline]
fn hash_int(n: i64) -> usize {
    let bits = n as u64;
    murmur64b_low(bits as u32, (bits >> 32) as u32) as usize
}

/// C++ `hashvec` for `LUA_VECTOR_SIZE` 3 with float components: `-0`
/// folds to `0`, each word is mixed with its high bits, then combined with
/// three primes.
#[inline]
fn hash_vec(v: [f32; 3]) -> usize {
    let [x, y, z] = v.map(|c| {
        let bits = c.to_bits();
        let bits = if bits == 0x8000_0000 { 0 } else { bits };
        bits ^ (bits >> 17)
    });
    (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ z.wrapping_mul(83_492_791)) as usize
}

/// C++ `arrayindex`: the 1-based array index a number key would have, if it
/// is an integer that fits in an `int`.
#[inline]
pub(crate) fn array_index(key: Value) -> Option<i64> {
    match key {
        Value::Number(n) => {
            let i = n as i32;
            if f64::from(i) == n {
                Some(i64::from(i))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The 0-based array slot for a 1-based index, if it is inside `len`.
#[inline]
fn array_slot(index: i64, len: usize) -> Option<usize> {
    let slot = usize::try_from(index.checked_sub(1)?).ok()?;
    if slot < len { Some(slot) } else { None }
}

fn ceillog2(k: usize) -> usize {
    let mut log = 0usize;
    while log < usize::BITS as usize && 1usize.checked_shl(log as u32).is_some_and(|p| p < k) {
        log = log.saturating_add(1);
    }
    log
}

fn next_pow2(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        n.checked_next_power_of_two().unwrap_or(MAXSIZE)
    }
}

/// The signed node offset from `from` to `to` (both below `MAXSIZE`).
#[inline]
fn offset(to: usize, from: usize) -> i32 {
    (to as i64).wrapping_sub(from as i64) as i32
}

#[inline]
fn step(index: usize, delta: i32) -> usize {
    index.wrapping_add_signed(delta as isize)
}

/// Approximate bytes of one hash node.
const NODE_BYTES: usize = 40;

impl Table {
    /// C++ `luaH_new(narray, nhash)`, used by table unit tests.
    #[cfg(test)]
    pub(crate) fn new(narray: usize, nhash: usize) -> Table {
        let mut table = Table {
            array: vec![Value::Nil; narray.min(MAXSIZE)],
            ..Table::default()
        };
        table.set_sizenode(next_pow2(nhash.min(MAXSIZE)));
        table
    }

    /// Exact hash-node slice length allocated for `nhash` keys.
    #[inline]
    pub(crate) fn node_len_for(nhash: usize) -> usize {
        next_pow2(nhash.min(MAXSIZE))
    }

    /// Builds a fresh table from pre-allocated `array` (already filled with
    /// `Value::Nil`) and `nodes` (already filled with `Node::default()`).
    #[inline]
    pub(crate) fn from_parts(array: Vec<Value>, nodes: Box<[Node]>) -> Table {
        let lastfree = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
        Table {
            array,
            nodes,
            lastfree,
            ..Table::default()
        }
    }

    /// Clones `self` into optional pooled backing buffers (empty `array` with
    /// exact capacity, `nodes` with exact length `self.nodes.len()`).
    #[inline]
    pub(crate) fn clone_with_buffers(
        &self,
        array: Option<Vec<Value>>,
        nodes: Option<Box<[Node]>>,
    ) -> Table {
        let array = if self.array.is_empty() {
            Vec::new()
        } else if let Some(mut buf) = array {
            buf.clear();
            buf.extend_from_slice(&self.array);
            buf
        } else {
            self.array.clone()
        };
        let nodes = if self.nodes.is_empty() {
            Box::default()
        } else if let Some(mut buf) = nodes
            && buf.len() == self.nodes.len()
        {
            buf.copy_from_slice(&self.nodes);
            buf
        } else {
            self.nodes.clone()
        };
        Table {
            array,
            nodes,
            meta: self.meta,
            lastfree: self.lastfree,
            aboundary: self.aboundary,
            tm_index_slot: Cell::new(self.tm_index_slot.get()),
            tm_flags: Cell::new(self.tm_flags.get()),
            readonly: self.readonly,
            safeenv: self.safeenv,
            has_gc_array: self.has_gc_array,
        }
    }

    /// Detaches backing buffers on GC sweep for bounded pool recycling.
    #[inline]
    pub(crate) fn take_buffers(&mut self) -> (Vec<Value>, Box<[Node]>) {
        (
            std::mem::take(&mut self.array),
            std::mem::take(&mut self.nodes),
        )
    }

    /// Bytes of storage, for the heap accounting.
    /// The bytes a hash part sized for `n` keys takes.
    pub(crate) fn node_bytes(n: usize) -> usize {
        n.checked_next_power_of_two()
            .unwrap_or(usize::MAX)
            .saturating_mul(NODE_BYTES)
    }

    /// The capacity `new(narray, nhash)` allocates.
    pub(crate) fn capacity_for(narray: usize, nhash: usize) -> usize {
        narray
            .min(MAXSIZE)
            .saturating_mul(16)
            .saturating_add(next_pow2(nhash.min(MAXSIZE)).saturating_mul(NODE_BYTES))
    }

    /// The array part, read-only.
    #[inline]
    pub(crate) fn array(&self) -> &[Value] {
        &self.array
    }

    /// The hash part, read-only.
    #[inline]
    pub(crate) fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// Swaps two in-bounds array slots without invalidating `aboundary` or
    /// `has_gc_array` (permuting existing slots introduces no new references).
    #[inline]
    pub(crate) fn swap_array(&mut self, i: usize, j: usize) {
        if let (Some(&a), Some(&b)) = (self.array.get(i), self.array.get(j)) {
            if a.is_nil() || b.is_nil() {
                self.aboundary = ABOUNDARY_INVALID;
            }
            self.array.swap(i, j);
        }
    }

    /// Mutable prefix `array[..n]` strictly for in-place permutation (`table.sort`)
    /// of existing non-nil slots `0..n`, preserving `aboundary` and `has_gc_array`.
    #[inline]
    pub(crate) fn array_prefix_mut_for_permute(&mut self, n: usize) -> Option<&mut [Value]> {
        self.array.get_mut(..n)
    }

    #[inline(always)]
    fn set_aboundary(&mut self, ab: usize) {
        if let Ok(next) = u32::try_from(ab)
            && next != ABOUNDARY_INVALID
        {
            self.aboundary = next;
        } else {
            self.aboundary = ABOUNDARY_INVALID;
        }
    }

    /// Fill every array slot with `val` while keeping `aboundary` and
    /// `has_gc_array` exact (`table.create`).
    pub(crate) fn fill_array(&mut self, val: Value) {
        self.array.fill(val);
        if val.is_nil() {
            self.aboundary = 0;
            self.has_gc_array = false;
        } else {
            self.set_aboundary(self.array.len());
            self.has_gc_array = !self.array.is_empty() && val.is_collectable();
        }
    }

    /// Maintain the dense-prefix invariant (`array[0..ab]` all non-nil and
    /// `array[ab..len]` all nil) on a single array slot write. Any write that
    /// creates a hole or populates a sparse index invalidates `aboundary` so
    /// sparse tables always use the exact Khuong-Morin search.
    #[inline(always)]
    fn note_array_write(&mut self, idx0: usize, is_nil: bool) {
        if self.aboundary == ABOUNDARY_INVALID {
            return;
        }
        let ab = self.aboundary as usize;
        if is_nil {
            if idx0.saturating_add(1) == ab {
                self.aboundary = ab.saturating_sub(1) as u32;
            } else if idx0 < ab {
                self.aboundary = ABOUNDARY_INVALID;
            }
        } else if idx0 == ab {
            self.set_aboundary(ab.saturating_add(1));
        } else if idx0 > ab {
            self.aboundary = ABOUNDARY_INVALID;
        }
    }

    /// Update `aboundary` after writing `len` elements at `dst_start..dst_end`
    /// whose dense prefix has `non_nil` non-nil values followed by
    /// `len - non_nil` nils.
    #[inline]
    fn update_aboundary_split(&mut self, dst_start: usize, dst_end: usize, non_nil: usize) {
        if self.aboundary == ABOUNDARY_INVALID {
            return;
        }
        let ab = self.aboundary as usize;
        let len = dst_end.saturating_sub(dst_start);
        if non_nil == len {
            if dst_start <= ab {
                self.set_aboundary(ab.max(dst_end));
            } else {
                self.aboundary = ABOUNDARY_INVALID;
            }
        } else if non_nil == 0 {
            if dst_start >= ab {
                // Writing nils into an already-nil suffix leaves `ab` intact.
            } else if dst_end >= ab {
                self.set_aboundary(dst_start);
            } else {
                self.aboundary = ABOUNDARY_INVALID;
            }
        } else if dst_start <= ab && dst_end >= ab {
            self.set_aboundary(dst_start.saturating_add(non_nil));
        } else {
            self.aboundary = ABOUNDARY_INVALID;
        }
    }

    /// Write a single array slot in bounds while keeping `aboundary` and
    /// `has_gc_array` exact.
    #[inline(always)]
    pub(crate) fn set_array_slot(&mut self, idx0: usize, val: Value) -> bool {
        if let Some(slot) = self.array.get_mut(idx0) {
            *slot = val;
            self.has_gc_array |= val.is_collectable();
            self.note_array_write(idx0, val.is_nil());
            true
        } else {
            false
        }
    }

    /// Copy `src` into `array[start..start + src.len()]` while maintaining
    /// `aboundary` for contiguous dense fills (`SETLIST`) and `has_gc_array`.
    /// Returns `Some(any_gc)` on success, `None` when out of bounds.
    pub(crate) fn set_array_range(&mut self, start: usize, src: &[Value]) -> Option<bool> {
        let end = start.checked_add(src.len())?;
        let dst = self.array.get_mut(start..end)?;
        dst.copy_from_slice(src);
        let mut any_gc = false;
        let mut any_nil = false;
        for &v in src {
            any_nil |= v.is_nil();
            any_gc |= v.is_collectable();
        }
        self.has_gc_array |= any_gc;
        if self.aboundary != ABOUNDARY_INVALID {
            let ab = self.aboundary as usize;
            if start <= ab && !any_nil {
                self.set_aboundary(ab.max(end));
            } else {
                self.aboundary = ABOUNDARY_INVALID;
            }
        }
        Some(any_gc)
    }

    /// Copy `array[src_start..src_start + len]` to `array[dst_start..]` in
    /// place while preserving `aboundary` and `has_gc_array`.
    pub(crate) fn copy_array_within(
        &mut self,
        src_start: usize,
        dst_start: usize,
        len: usize,
    ) -> bool {
        let Some(src_end) = src_start.checked_add(len) else {
            return false;
        };
        let Some(dst_end) = dst_start.checked_add(len) else {
            return false;
        };
        if src_end > self.array.len() || dst_end > self.array.len() {
            return false;
        }
        self.array.copy_within(src_start..src_end, dst_start);
        if self.aboundary != ABOUNDARY_INVALID {
            let ab = self.aboundary as usize;
            let mid = ab.clamp(src_start, src_end);
            self.update_aboundary_split(dst_start, dst_end, mid.saturating_sub(src_start));
        }
        true
    }

    /// Copy `src.array[src_start..src_start + len]` into
    /// `self.array[dst_start..]` while preserving `aboundary` and
    /// propagating `has_gc_array`.
    pub(crate) fn copy_array_from(
        &mut self,
        dst_start: usize,
        src: &Table,
        src_start: usize,
        len: usize,
    ) -> bool {
        let Some(src_end) = src_start.checked_add(len) else {
            return false;
        };
        let Some(dst_end) = dst_start.checked_add(len) else {
            return false;
        };
        let (Some(from), Some(to)) = (
            src.array.get(src_start..src_end),
            self.array.get_mut(dst_start..dst_end),
        ) else {
            return false;
        };
        to.copy_from_slice(from);
        self.has_gc_array |= src.has_gc_array;
        if self.aboundary != ABOUNDARY_INVALID {
            if src.aboundary != ABOUNDARY_INVALID {
                let src_ab = src.aboundary as usize;
                let mid = src_ab.clamp(src_start, src_end);
                self.update_aboundary_split(dst_start, dst_end, mid.saturating_sub(src_start));
            } else {
                let ab = self.aboundary as usize;
                if dst_start <= ab && from.iter().all(|v| !v.is_nil()) {
                    self.set_aboundary(ab.max(dst_end));
                } else {
                    self.aboundary = ABOUNDARY_INVALID;
                }
            }
        }
        true
    }

    pub(crate) fn capacity_bytes(&self) -> usize {
        self.array
            .len()
            .saturating_mul(16)
            .saturating_add(self.nodes.len().saturating_mul(NODE_BYTES))
    }

    fn set_sizenode(&mut self, n: usize) {
        self.nodes = if n == 0 {
            Box::default()
        } else {
            vec![Node::default(); n].into_boxed_slice()
        };
        self.lastfree = u32::try_from(n).unwrap_or(u32::MAX);
        self.tm_index_slot.set(TM_SLOT_NONE);
        self.tm_flags.set(0);
    }

    #[inline]
    fn main_position(&self, key: Value) -> usize {
        hash_value(key) & self.nodes.len().wrapping_sub(1)
    }

    #[inline]
    fn find_node(&self, key: Value) -> Option<usize> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut i = self.main_position(key);
        loop {
            let node = self.nodes.get(i)?;
            if !node.dead && node.key.raw_eq(key) {
                return Some(i);
            }
            if node.next == 0 {
                return None;
            }
            i = step(i, node.next);
        }
    }

    #[inline]
    fn find_str(&self, key: StrId) -> Option<usize> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut i = hash_str(key) & self.nodes.len().wrapping_sub(1);
        loop {
            let node = self.nodes.get(i)?;
            if let Value::String(s) = node.key
                && s == key
                && !node.dead
            {
                return Some(i);
            }
            if node.next == 0 {
                return None;
            }
            i = step(i, node.next);
        }
    }

    #[inline]
    pub(crate) fn get_str(&self, key: StrId) -> Value {
        self.find_str(key)
            .and_then(|i| self.nodes.get(i))
            .map_or(Value::Nil, |n| n.val)
    }

    /// String lookup accelerated by a per-instruction inline slot cache,
    /// returning a direct `&Value` borrow on live hits so callers copy the
    /// 16-byte `Value` without scalarizing `(tag, [u8; 15])` or using `sret`.
    #[inline(always)]
    pub(crate) fn get_str_cached_ref(
        &self,
        key: StrId,
        cache: Option<&AtomicU16>,
    ) -> Option<&Value> {
        let mut tried = usize::MAX;
        if let Some(slot) = cache {
            let idx = usize::from(slot.load(Ordering::Relaxed));
            if let Some(node) = self.nodes.get(idx) {
                if let Value::String(s) = node.key
                    && s == key
                    && !node.val.is_nil()
                {
                    return Some(&node.val);
                }
                tried = idx;
            }
        }
        let len = self.nodes.len();
        if len == 0 {
            return None;
        }
        let mp = hash_str(key) & len.wrapping_sub(1);
        if let Some(node) = self.nodes.get(mp) {
            if mp != tried
                && let Value::String(s) = node.key
                && s == key
                && !node.val.is_nil()
            {
                if let (Some(slot), Ok(idx)) = (cache, u16::try_from(mp)) {
                    slot.store(idx, Ordering::Relaxed);
                }
                return Some(&node.val);
            }
            if node.next == 0 {
                return None;
            }
        }
        self.get_str_cached_miss_ref(key, cache)
    }

    /// `__index` lookup on a metatable accelerated by `tm_index_slot` and
    /// `TM_FLAG_INDEX`. Returns `None` when absent or nil.
    #[inline(always)]
    pub(crate) fn get_str_hint(&self, key: StrId) -> Option<&Value> {
        if self.nodes.is_empty() || (self.tm_flags.get() & TM_FLAG_INDEX) != 0 {
            return None;
        }
        let idx = usize::from(self.tm_index_slot.get());
        if let Some(node) = self.nodes.get(idx)
            && let Value::String(s) = node.key
            && s == key
        {
            if !node.val.is_nil() {
                return Some(&node.val);
            }
            if !node.dead {
                self.tm_flags.set(self.tm_flags.get() | TM_FLAG_INDEX);
                return None;
            }
        }
        self.get_str_hint_miss(key)
    }

    #[inline(never)]
    fn get_str_hint_miss(&self, key: StrId) -> Option<&Value> {
        if let Some(i) = self.find_str(key)
            && let Some(node) = self.nodes.get(i)
            && !node.val.is_nil()
        {
            if let Ok(idx) = u16::try_from(i) {
                self.tm_index_slot.set(idx);
            }
            return Some(&node.val);
        }
        self.tm_flags.set(self.tm_flags.get() | TM_FLAG_INDEX);
        None
    }

    /// Metamethod lookup with negative caching under `flag` (`TM_FLAG_*`).
    #[inline(always)]
    pub(crate) fn get_tm_cached(&self, key: StrId, flag: u8) -> Value {
        if self.nodes.is_empty() || (self.tm_flags.get() & flag) != 0 {
            return Value::Nil;
        }
        let v = self.get_str(key);
        if v.is_nil() {
            self.tm_flags.set(self.tm_flags.get() | flag);
        }
        v
    }

    #[inline(never)]
    fn get_str_cached_miss_ref(&self, key: StrId, cache: Option<&AtomicU16>) -> Option<&Value> {
        if let Some(i) = self.find_str(key) {
            if let (Some(slot), Ok(idx)) = (cache, u16::try_from(i)) {
                slot.store(idx, Ordering::Relaxed);
            }
            return self.nodes.get(i).and_then(
                |n| {
                    if n.val.is_nil() { None } else { Some(&n.val) }
                },
            );
        }
        None
    }

    #[inline]
    pub(crate) fn get_int(&self, index: i64) -> Value {
        if let Some(slot) = array_slot(index, self.array.len()) {
            return *self.array.get(slot).unwrap_or(&Value::Nil);
        }
        self.get_hash(Value::Number(index as f64))
    }

    #[inline]
    pub(crate) fn get_str_ref(&self, key: StrId) -> Option<&Value> {
        self.find_str(key)
            .and_then(|i| self.nodes.get(i))
            .map(|n| &n.val)
            .filter(|v| !v.is_nil())
    }

    #[inline]
    pub(crate) fn get_int_ref(&self, index: i64) -> Option<&Value> {
        if let Some(slot) = array_slot(index, self.array.len()) {
            return self.array.get(slot).filter(|v| !v.is_nil());
        }
        self.get_hash_ref(Value::Number(index as f64))
    }

    #[inline]
    fn get_hash_ref(&self, key: Value) -> Option<&Value> {
        self.find_node(key)
            .and_then(|i| self.nodes.get(i))
            .map(|n| &n.val)
            .filter(|v| !v.is_nil())
    }

    /// Raw get returning `Some(&Value)` for a present non-nil entry and `None`
    /// otherwise, avoiding 16-byte value copies across tag checks.
    #[inline]
    pub(crate) fn get_ref(&self, key: Value) -> Option<&Value> {
        match key {
            Value::String(s) => self.get_str_ref(s),
            Value::Number(_) => match array_index(key) {
                Some(i) => self.get_int_ref(i),
                None => self.get_hash_ref(key),
            },
            Value::Nil => None,
            _ => self.get_hash_ref(key),
        }
    }

    #[inline]
    fn get_hash(&self, key: Value) -> Value {
        self.find_node(key)
            .and_then(|i| self.nodes.get(i))
            .map_or(Value::Nil, |n| n.val)
    }

    /// Raw get (C++ `luaH_get`).
    #[inline]
    pub(crate) fn get(&self, key: Value) -> Value {
        match key {
            Value::String(s) => self.get_str(s),
            Value::Number(_) => match array_index(key) {
                Some(i) => self.get_int(i),
                None => self.get_hash(key),
            },
            Value::Nil => Value::Nil,
            _ => self.get_hash(key),
        }
    }

    /// Raw set (C++ `luaH_set` followed by the store). As in C++, a missing
    /// key is created even when the value is nil; that is what drives the
    /// `sizearray+1` rehash trigger D4 pins.
    ///
    /// A key the table has a slot for takes one lookup, which finds the
    /// slot and writes (docs/luau-safe-vm-register-window.md, 4.4). Only
    /// a new key is sized: its growth is checked against `budget` before
    /// the table changes (a refused store leaves the table as it was) and
    /// settled after.
    pub(crate) fn set(
        &mut self,
        key: Value,
        val: Value,
        budget: &mut Budget,
    ) -> Result<(), TableError> {
        if let Value::Number(n) = key {
            let i = n as i32;
            if f64::from(i) == n && i >= 1 {
                let slot = i.wrapping_sub(1) as usize;
                if slot < self.array.len() {
                    let _ = self.set_array_slot(slot, val);
                    return Ok(());
                }
                if slot == self.array.len()
                    && slot < MAXSIZE
                    && self.nodes.is_empty()
                    && self.aboundary as usize == slot
                {
                    let next_len = next_pow2(slot.saturating_add(1));
                    let before = self.capacity_bytes();
                    let after = next_len.saturating_mul(16);
                    budget
                        .check(after.saturating_sub(before))
                        .map_err(|_| TableError::Memory)?;
                    self.array.resize(next_len, Value::Nil);
                    let _ = self.set_array_slot(slot, val);
                    budget.settle(before, self.capacity_bytes());
                    return Ok(());
                }
            }
        }
        if let Some(slot) = self.hash_slot_mut(key) {
            *slot = val;
            if matches!(key, Value::String(_)) {
                self.tm_flags.set(0);
            }
            return Ok(());
        }
        let key = Self::new_key(key)?;
        let next_array = (self.array.len() as i64).saturating_add(1);
        if array_index(key) != Some(next_array) && self.insert_node(key, val) {
            return Ok(());
        }
        let (nasize, nh) = self.rehash_sizes(Some(key));
        let before = self.capacity_bytes();
        let grown = nasize
            .saturating_mul(16)
            .saturating_add(Self::node_bytes(nh));
        budget
            .check(grown.saturating_sub(before))
            .map_err(|_| TableError::Memory)?;
        let result = self.resize(nasize, nh);
        budget.settle(before, self.capacity_bytes());
        result?;
        self.array_or_newkey(key, val)
    }

    /// Hash-part slot lookup for `key` (excluding array-part integers).
    #[inline]
    fn hash_slot_mut(&mut self, key: Value) -> Option<&mut Value> {
        let i = match key {
            Value::String(s) => self.find_str(s)?,
            Value::Nil => return None,
            _ => self.find_node(key)?,
        };
        self.nodes.get_mut(i).map(|n| &mut n.val)
    }

    /// Store `val` into an existing slot of `key` when doing so adds no key and
    /// cannot trigger `__newindex`: writable table, slot exists, and either
    /// already holds a non-nil value or the table has no metatable.
    #[inline(always)]
    pub(crate) fn set_live_slot(&mut self, key: Value, val: &Value) -> bool {
        if self.readonly {
            return false;
        }
        let no_meta = self.meta.is_none();
        if let Value::Number(_) = key
            && let Some(i) = array_index(key)
            && let Some(slot) = array_slot(i, self.array.len())
        {
            if let Some(entry) = self.array.get_mut(slot)
                && (!entry.is_nil() || no_meta)
            {
                *entry = *val;
                self.has_gc_array |= val.is_collectable();
                self.note_array_write(slot, val.is_nil());
                return true;
            }
            return false;
        }
        if let Some(entry) = self.hash_slot_mut(key)
            && (!entry.is_nil() || no_meta)
        {
            *entry = *val;
            if matches!(key, Value::String(_)) {
                self.tm_flags.set(0);
            }
            return true;
        }
        false
    }

    /// Direct 0-based array in-place store (`SETTABLE` / `SETTABLEN`) when the
    /// table is writable and either the slot is non-nil or the table has no
    /// metatable.
    #[inline(always)]
    pub(crate) fn set_live_array_slot(&mut self, idx0: usize, val: &Value) -> bool {
        if self.readonly {
            return false;
        }
        if let Some(entry) = self.array.get_mut(idx0) {
            let was_nil = entry.is_nil();
            if was_nil && self.meta.is_some() {
                return false;
            }
            *entry = *val;
            self.has_gc_array |= val.is_collectable();
            let is_nil = val.is_nil();
            if was_nil || is_nil {
                self.note_array_write(idx0, is_nil);
            }
            return true;
        }
        false
    }

    /// Store `val` into an existing string slot accelerated by a
    /// per-instruction inline slot cache.
    #[inline(always)]
    pub(crate) fn set_live_str_slot_cached(
        &mut self,
        key: StrId,
        val: &Value,
        cache: Option<&AtomicU16>,
    ) -> bool {
        if self.readonly {
            return false;
        }
        if let Some(slot) = cache {
            let idx = usize::from(slot.load(Ordering::Relaxed));
            if let Some(node) = self.nodes.get_mut(idx)
                && let Value::String(s) = node.key
                && s == key
            {
                if !node.val.is_nil() {
                    node.val = *val;
                    self.tm_flags.set(0);
                    return true;
                }
                if !node.dead && self.meta.is_none() {
                    node.val = *val;
                    self.tm_flags.set(0);
                    return true;
                }
            }
        }
        self.set_live_str_slot_cached_miss(key, val, cache)
    }

    #[inline(never)]
    fn set_live_str_slot_cached_miss(
        &mut self,
        key: StrId,
        val: &Value,
        cache: Option<&AtomicU16>,
    ) -> bool {
        let Some(i) = self.find_str(key) else {
            return false;
        };
        if let (Some(slot), Ok(idx)) = (cache, u16::try_from(i)) {
            slot.store(idx, Ordering::Relaxed);
        }
        let no_meta = self.meta.is_none();
        if let Some(node) = self.nodes.get_mut(i)
            && (!node.val.is_nil() || no_meta)
        {
            node.val = *val;
            self.tm_flags.set(0);
            return true;
        }
        false
    }

    /// A key the table has no slot for, checked for insertion (C++
    /// `luaH_newkey`'s errors).
    fn new_key(key: Value) -> Result<Value, TableError> {
        match key {
            Value::Nil => Err(TableError::NilIndex),
            Value::Number(n) if n.is_nan() => Err(TableError::NanIndex),
            Value::Vector(v) if v.iter().any(|c| c.is_nan()) => Err(TableError::VectorNanIndex),
            // Stored as given: `-0` stays `-0`, as in C++ (`hash_num` gives
            // both zeros one node and `raw_eq` finds either).
            _ => Ok(key),
        }
    }

    /// The tail of `luaH_set` after a rehash: the key now goes to the array
    /// part or a node (a rehash always leaves room for it).
    fn array_or_newkey(&mut self, key: Value, val: Value) -> Result<(), TableError> {
        if let Some(i) = array_index(key)
            && let Some(slot) = array_slot(i, self.array.len())
            && self.set_array_slot(slot, val)
        {
            return Ok(());
        }
        if let Some(node) = self.find_node(key).and_then(|i| self.nodes.get_mut(i)) {
            node.val = val;
            if matches!(key, Value::String(_)) {
                self.tm_flags.set(0);
            }
            return Ok(());
        }
        if !self.insert_node(key, val) {
            // Only reachable if the sizing undercounted; grow geometrically.
            let keep = std::mem::take(&mut self.nodes);
            let size = keep.len().saturating_mul(2).max(1);
            if size > MAXSIZE {
                return Err(TableError::Overflow);
            }
            self.set_sizenode(size);
            for node in keep.iter().rev() {
                if !node.key.is_nil() && !node.val.is_nil() {
                    self.insert_node(node.key, node.val);
                }
            }
            self.insert_node(key, val);
        }
        Ok(())
    }

    /// C++ `getfreepos`.
    fn free_pos(&mut self) -> Option<usize> {
        while self.lastfree > 0 {
            self.lastfree = self.lastfree.saturating_sub(1);
            let pos = self.lastfree as usize;
            if self.nodes.get(pos).is_some_and(|n| n.key.is_nil()) {
                return Some(pos);
            }
        }
        None
    }

    /// The placement half of `luaH_newkey` for a key known to be absent.
    /// Returns false when there is no free node (the caller rehashes).
    fn insert_node(&mut self, key: Value, val: Value) -> bool {
        if self.nodes.is_empty() {
            return false;
        }
        let mut mp = self.main_position(key);
        let taken = self.nodes.get(mp).is_some_and(|n| !n.val.is_nil());
        if taken {
            let Some(free) = self.free_pos() else {
                return false;
            };
            let collider_key = self.nodes.get(mp).map_or(Value::Nil, |n| n.key);
            let other = self.main_position(collider_key);
            if other != mp {
                // The colliding node is out of its main position: move it to
                // the free node and give `mp` to the new key.
                let mut prev = other;
                loop {
                    let Some(node) = self.nodes.get(prev) else {
                        return false;
                    };
                    let next = step(prev, node.next);
                    if next == mp || node.next == 0 {
                        break;
                    }
                    prev = next;
                }
                let moved = self.nodes.get(mp).copied().unwrap_or_default();
                if let Some(node) = self.nodes.get_mut(prev) {
                    node.next = offset(free, prev);
                }
                if let Some(node) = self.nodes.get_mut(free) {
                    *node = moved;
                    if moved.next != 0 {
                        node.next = moved.next.wrapping_add(offset(mp, free));
                    }
                }
                if let Some(node) = self.nodes.get_mut(mp) {
                    node.next = 0;
                    node.val = Value::Nil;
                }
            } else {
                // The colliding node is in its main position: chain the new
                // key in the free node after it.
                let mp_next = self.nodes.get(mp).map_or(0, |n| n.next);
                if let Some(node) = self.nodes.get_mut(free) {
                    node.next = if mp_next != 0 {
                        offset(step(mp, mp_next), free)
                    } else {
                        0
                    };
                }
                if let Some(node) = self.nodes.get_mut(mp) {
                    node.next = offset(free, mp);
                }
                mp = free;
            }
        }
        if let Some(node) = self.nodes.get_mut(mp) {
            node.key = key;
            node.val = val;
            node.dead = false;
        }
        if matches!(key, Value::String(_)) {
            self.tm_flags.set(0);
        }
        true
    }

    /// C++ `numusearray`.
    fn numusearray(&self, nums: &mut [usize; MAXBITS + 1]) -> usize {
        let mut ause = 0usize;
        let mut i = 1usize;
        let len = self.array.len();
        let mut ttlg = 1usize;
        for num in nums.iter_mut() {
            let mut lc = 0usize;
            let mut lim = ttlg;
            if lim > len {
                lim = len;
                if i > lim {
                    break;
                }
            }
            while i <= lim {
                if self
                    .array
                    .get(i.wrapping_sub(1))
                    .is_some_and(|v| !v.is_nil())
                {
                    lc = lc.saturating_add(1);
                }
                i = i.saturating_add(1);
            }
            *num = num.saturating_add(lc);
            ause = ause.saturating_add(lc);
            ttlg = ttlg.saturating_mul(2);
        }
        ause
    }

    /// C++ `countint`.
    fn countint(key: Value, nums: &mut [usize; MAXBITS + 1]) -> usize {
        match array_index(key) {
            Some(i) if i > 0 && (i as usize) <= MAXSIZE => {
                if let Some(n) = nums.get_mut(ceillog2(i as usize)) {
                    *n = n.saturating_add(1);
                }
                1
            }
            _ => 0,
        }
    }

    /// C++ `computesizes`.
    fn computesizes(nums: &[usize; MAXBITS + 1], narray: &mut usize) -> usize {
        let (mut a, mut na, mut n) = (0usize, 0usize, 0usize);
        let mut twotoi = 1usize;
        let mut i = 0usize;
        while twotoi / 2 < *narray {
            let ni = nums.get(i).copied().unwrap_or(0);
            if ni > 0 {
                a = a.saturating_add(ni);
                if a > twotoi / 2 {
                    n = twotoi;
                    na = a;
                }
            }
            if a == *narray {
                break;
            }
            i = i.saturating_add(1);
            twotoi = twotoi.saturating_mul(2);
        }
        *narray = n;
        na
    }

    /// C++ `adjustasize`: grows a proposed array size over the keys that
    /// already follow it.
    fn adjustasize(&self, mut size: usize, ek: Option<Value>) -> usize {
        let tbound = !self.nodes.is_empty() || size < self.array.len();
        let ekindex = ek.and_then(array_index).unwrap_or(-1);
        while (size as i64).saturating_add(1) == ekindex
            || (tbound && !self.get_int((size as i64).saturating_add(1)).is_nil())
        {
            size = size.saturating_add(1);
        }
        size
    }

    /// The array and hash sizes C++ `rehash` picks.
    fn rehash_sizes(&self, ek: Option<Value>) -> (usize, usize) {
        let mut nums = [0usize; MAXBITS + 1];
        let mut nasize = self.numusearray(&mut nums);
        let mut totaluse = nasize;
        for node in &self.nodes {
            if !node.key.is_nil() && !node.val.is_nil() {
                nasize = nasize.saturating_add(Self::countint(node.key, &mut nums));
                totaluse = totaluse.saturating_add(1);
            }
        }
        if let Some(ek) = ek {
            nasize = nasize.saturating_add(Self::countint(ek, &mut nums));
        }
        totaluse = totaluse.saturating_add(1);
        let na = Self::computesizes(&nums, &mut nasize);
        let mut nh = totaluse.saturating_sub(na);
        let nadjusted = self.adjustasize(nasize, ek);
        let aextra = nadjusted.saturating_sub(nasize);
        if aextra != 0 {
            nh = nh.saturating_sub(aextra);
            nasize = nadjusted.saturating_add(aextra);
            nasize = self.adjustasize(nasize, ek);
        }
        (nasize, nh)
    }

    /// C++ `resize`.
    fn resize(&mut self, nasize: usize, nhsize: usize) -> Result<(), TableError> {
        if nasize > MAXSIZE || nhsize > MAXSIZE {
            return Err(TableError::Overflow);
        }
        let old = std::mem::take(&mut self.nodes);
        self.set_sizenode(next_pow2(nhsize));
        if nasize > self.array.len() {
            // Appending Nil slots preserves an active dense-prefix `aboundary`.
            self.array.resize(nasize, Value::Nil);
        }
        if nasize < self.array.len() {
            self.aboundary = ABOUNDARY_INVALID;
            let tail: Vec<Value> = self.array.split_off(nasize);
            for (i, v) in tail.into_iter().enumerate() {
                if !v.is_nil() {
                    let key = Value::Number(nasize.saturating_add(i).saturating_add(1) as f64);
                    self.array_or_newkey(key, v)?;
                }
            }
        }
        for node in old.iter().rev() {
            if !node.key.is_nil() && !node.val.is_nil() {
                self.array_or_newkey(node.key, node.val)?;
            }
        }
        Ok(())
    }

    /// Write a string key into slot 0 of a freshly created 1-node table
    /// (`table.pack`), skipping key lookup and hashing.
    #[inline]
    pub(crate) fn set_fresh_str_node(&mut self, key: StrId, val: Value) -> bool {
        if self.nodes.len() == 1
            && let Some(node) = self.nodes.first_mut()
            && node.key.is_nil()
        {
            node.key = Value::String(key);
            node.val = val;
            node.next = 0;
            node.dead = false;
            self.lastfree = 0;
            self.tm_flags.set(0);
            true
        } else {
            false
        }
    }

    /// C++ `luaH_resizearray`, used by `SETLIST`, with the growth checked
    /// against `budget` first and settled after.
    pub(crate) fn resize_array(
        &mut self,
        nasize: usize,
        budget: &mut Budget,
    ) -> Result<(), TableError> {
        if nasize > self.array.len() && nasize <= MAXSIZE {
            let no_hash_int = self.nodes.is_empty()
                || (self.nodes.len() == 1
                    && self
                        .nodes
                        .first()
                        .is_some_and(|n| !n.val.is_nil() && !matches!(n.key, Value::Number(_))));
            if no_hash_int {
                let before = self.capacity_bytes();
                let after = nasize
                    .saturating_mul(16)
                    .saturating_add(self.nodes.len().saturating_mul(NODE_BYTES));
                budget
                    .check(after.saturating_sub(before))
                    .map_err(|_| TableError::Memory)?;
                self.array.resize(nasize, Value::Nil);
                budget.settle(before, self.capacity_bytes());
                return Ok(());
            }
        }
        let asize = self.adjustasize(nasize, None);
        let hsize = self.nodes.len();
        let before = self.capacity_bytes();
        budget
            .check(Self::capacity_for(asize, hsize).saturating_sub(before))
            .map_err(|_| TableError::Memory)?;
        let result = self.resize(asize, hsize);
        budget.settle(before, self.capacity_bytes());
        result
    }

    /// Removes the entries a collection cleared (C++ `cleartable`): an
    /// array slot whose value is cleared, a node whose key or value is.
    /// A removed node with a collectable key becomes dead (`removeentry`).
    pub(crate) fn clear_entries(&mut self, mut cleared: impl FnMut(Value) -> bool) {
        let mut array_changed = false;
        for v in &mut self.array {
            if cleared(*v) {
                *v = Value::Nil;
                array_changed = true;
            }
        }
        if array_changed {
            self.aboundary = ABOUNDARY_INVALID;
        }
        for node in &mut self.nodes {
            if node.val.is_nil() {
                if node.key.is_collectable() {
                    node.dead = true;
                }
            } else if cleared(node.key) || cleared(node.val) {
                node.val = Value::Nil;
                node.dead = node.key.is_collectable();
            }
        }
    }

    /// The shrink C++ `cleartable` applies to a weak table whose mode has
    /// `s`: when fewer than 3/8 of the nodes hold a value, the hash part
    /// is resized to the live count (`luaH_resizehash`), and the smaller
    /// size settled with `budget`. C++ `tableresizeprotected` ignores a
    /// failure: here the only one is `budget` refusing the new nodes, which
    /// skips the shrink (`resize` itself fails only past `MAXSIZE`, which a
    /// shrink cannot reach).
    pub(crate) fn shrink_hash(&mut self, budget: &mut Budget) {
        let size = self.nodes.len();
        let active = self.nodes.iter().filter(|n| !n.val.is_nil()).count();
        if active >= size.saturating_mul(3) / 8 {
            return;
        }
        // The new nodes are allocated before the old ones are freed (C++
        // `setnodevector`); a refused allocation leaves the table as it was.
        // No live node means no allocation (C++ uses the dummy node), so
        // nothing can refuse it, even over a lowered limit.
        if active > 0
            && budget
                .check(next_pow2(active).saturating_mul(NODE_BYTES))
                .is_err()
        {
            return;
        }
        let before = self.capacity_bytes();
        let _ = self.resize(self.array.len(), active);
        budget.settle(before, self.capacity_bytes());
    }

    /// C++ `luaH_clear`: every entry is removed and both parts keep their
    /// capacity.
    pub(crate) fn clear(&mut self) {
        self.aboundary = 0;
        self.has_gc_array = false;
        self.tm_index_slot.set(TM_SLOT_NONE);
        self.tm_flags.set(0);
        self.array.fill(Value::Nil);
        self.nodes.fill(Node::default());
        self.lastfree = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
    }

    /// C++ `maxn`: the largest positive numeric key, scanning the array
    /// part and then the hash part.
    pub(crate) fn max_number_key(&self) -> f64 {
        let mut max = 0.0f64;
        for (i, v) in self.array.iter().enumerate() {
            if !v.is_nil() {
                max = i.saturating_add(1) as f64;
            }
        }
        for node in &self.nodes {
            if let Value::Number(k) = node.key
                && !node.val.is_nil()
                && k > max
            {
                max = k;
            }
        }
        max
    }

    /// Slots in both parts (C++ `sizearray + sizenode`, with the dummy node
    /// counted as one, as `table.move`'s sparse test sees it).
    pub(crate) fn slot_count(&self) -> usize {
        self.array.len().saturating_add(self.nodes.len().max(1))
    }

    /// C++ `luaH_getn`, with an O(1) dense-prefix cache (`aboundary`).
    ///
    /// When `aboundary != ABOUNDARY_INVALID`, `array[0..ab]` are all non-nil
    /// and `array[ab..j]` are all nil, so `ab` is the unique border in the
    /// array part. Any hole or sparse write invalidates `aboundary`, and sparse
    /// tables always run the exact Khuong-Morin binary search without caching
    /// so `#t` is completely independent of prior reads.
    pub(crate) fn len(&self) -> usize {
        let j = self.array.len();
        if self.aboundary != ABOUNDARY_INVALID {
            return (self.aboundary as usize).min(j);
        }
        if j > 0
            && self
                .array
                .get(j.wrapping_sub(1))
                .is_some_and(|v| v.is_nil())
        {
            // Binary search for a border in the array part (Khuong-Morin).
            let mut base = 0usize;
            let mut rest = j;
            loop {
                let half = rest >> 1;
                if half == 0 {
                    break;
                }
                let probe = base.saturating_add(half);
                if self.array.get(probe).is_some_and(|v| !v.is_nil()) {
                    base = probe;
                }
                rest = rest.saturating_sub(half);
            }
            usize::from(self.array.get(base).is_some_and(|v| !v.is_nil())).saturating_add(base)
        } else {
            // C++ asserts the array part is a border here: the rehash
            // trigger keeps `sizearray + 1` out of the hash part.
            j
        }
    }

    /// The traversal step shared by `next` and `FORGLOOP`: from cursor
    /// `index` (0 = start; array slots first, then nodes in slot order)
    /// find the next live entry, returning the cursor to resume from.
    #[inline]
    pub(crate) fn next_from(&self, mut index: usize) -> Option<(usize, Value, Value)> {
        let sizearray = self.array.len();
        while index < sizearray {
            if let Some(&v) = self.array.get(index)
                && !v.is_nil()
            {
                let next = index.saturating_add(1);
                return Some((next, Value::Number(next as f64), v));
            }
            index = index.saturating_add(1);
        }
        let mut node_index = index.saturating_sub(sizearray);
        while let Some(node) = self.nodes.get(node_index) {
            if !node.val.is_nil() {
                return Some((
                    sizearray.saturating_add(node_index).saturating_add(1),
                    node.key,
                    node.val,
                ));
            }
            node_index = node_index.saturating_add(1);
        }
        None
    }

    #[inline(never)]
    pub(crate) fn next_from_slow(&self, index: usize) -> Option<(usize, Value, Value)> {
        self.next_from(index)
    }

    /// The cursor after `key` for `next` (C++ `luaH_next`'s index lookup).
    /// Dead keys are accepted. `None` means the key is not in the table.
    pub(crate) fn cursor_after(&self, key: Value) -> Option<usize> {
        if key.is_nil() {
            return Some(0);
        }
        if let Some(slot) = array_index(key).and_then(|i| array_slot(i, self.array.len())) {
            return Some(slot.saturating_add(1));
        }
        if self.nodes.is_empty() {
            return None;
        }
        // C++ `findindex`: the chain from the main position, where a dead
        // key still matches (it is collectable, so `raw_eq` is identity).
        let mut i = self.main_position(key);
        loop {
            let node = self.nodes.get(i)?;
            if node.key.raw_eq(key) {
                return Some(self.array.len().saturating_add(i).saturating_add(1));
            }
            if node.next == 0 {
                return None;
            }
            i = step(i, node.next);
        }
    }

    /// Visits the values this table holds strongly, for the collector
    /// (C++ `traversetable`): array values unless values are weak, then
    /// each live node's key unless keys are weak and value unless values
    /// are weak. The metatable is the caller's. An empty node is not
    /// visited, and one with a collectable key becomes dead (C++
    /// `removeentry`): lookups no longer find it, it stays a valid `next`
    /// cursor by identity, and the object it named may be collected
    /// (memory safety never depends on liveness, heap.rs). A table weak in
    /// both keys and values holds nothing strongly and is left as it is,
    /// dead keys included: C++ `traversetable` returns before its node loop.
    pub(crate) fn trace(
        &mut self,
        weak_keys: bool,
        weak_values: bool,
        mut visit: impl FnMut(Value),
    ) {
        if weak_keys && weak_values {
            return;
        }
        if !weak_values && self.has_gc_array {
            let mut saw_gc = false;
            for &v in &self.array {
                if v.is_collectable() {
                    saw_gc = true;
                    visit(v);
                }
            }
            if !saw_gc {
                self.has_gc_array = false;
            }
        }
        for node in &mut self.nodes {
            if node.val.is_nil() {
                if node.key.is_collectable() {
                    node.dead = true;
                }
            } else {
                if !weak_keys && node.key.is_collectable() {
                    visit(node.key);
                }
                if !weak_values && node.val.is_collectable() {
                    visit(node.val);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Table;
    use crate::budget::Budget;
    use crate::value::Value;

    /// A sparse table: 16 nodes, `live` of them holding a value.
    fn sparse(live: i32) -> Table {
        let mut budget = Budget::new(None);
        let mut t = Table::new(0, 16);
        for i in 0..16 {
            let key = Value::Number(f64::from(i) + 0.5);
            assert!(t.set(key, Value::Boolean(true), &mut budget).is_ok());
            if i >= live {
                assert!(t.set(key, Value::Nil, &mut budget).is_ok());
            }
        }
        t
    }

    #[test]
    fn a_shrink_the_budget_refuses_leaves_the_table_as_it_was() {
        let mut budget = Budget::new(None);
        budget.set_blocked(true);
        let mut t = sparse(2);
        t.shrink_hash(&mut budget);
        assert_eq!(t.nodes.len(), 16);

        budget.set_blocked(false);
        t.shrink_hash(&mut budget);
        assert_eq!(t.nodes.len(), 2);
    }

    #[test]
    fn an_empty_shrink_allocates_nothing_so_a_lowered_limit_allows_it() {
        let mut budget = Budget::new(None);
        assert!(budget.charge(4096).is_ok());
        budget.set_limit(Some(16));
        let mut t = sparse(0);
        t.shrink_hash(&mut budget);
        assert!(t.nodes.is_empty());
        assert!(!budget.exhausted());
    }

    #[test]
    fn copy_array_preserves_dense_aboundary_and_has_gc_array() {
        let mut t = Table::new(8, 0);
        for i in 0..4 {
            assert!(t.set_array_slot(i, Value::Number(i as f64)));
        }
        assert_eq!(t.aboundary, 4);
        assert!(!t.has_gc_array);
        assert!(t.copy_array_within(0, 2, 4));
        assert_eq!(t.aboundary, 6);
        assert_eq!(t.len(), 6);
        // Shift a mixed range [3..7] (3 non-nil, 1 nil) down to [2..6]: dense prefix becomes 5.
        assert!(t.copy_array_within(3, 2, 4));
        assert_eq!(t.aboundary, 5);
        assert_eq!(t.len(), 5);
        // Copy from a table holding a collectable propagates `has_gc_array`.
        let mut src = Table::new(4, 0);
        src.fill_array(Value::Table(crate::value::TableId(1)));
        assert!(src.has_gc_array);
        assert_eq!(src.aboundary, 4);
        assert!(t.copy_array_from(0, &src, 0, 4));
        assert!(t.has_gc_array);
        assert_eq!(t.aboundary, 5);
        // Overwrite with numbers; trace observes 0 collectables and clears `has_gc_array`.
        for i in 0..5 {
            assert!(t.set_array_slot(i, Value::Number(1.0)));
        }
        let mut visited = 0usize;
        t.trace(false, false, |_| visited = visited.saturating_add(1));
        assert_eq!(visited, 0);
        assert!(!t.has_gc_array);
    }

    #[test]
    fn tm_flags_and_hint_invalidate_on_nil_dead_clear_and_reinsert() {
        let mut budget = Budget::new(None);
        let mut mt = Table::new(0, 4);
        let k_index = crate::value::StrId::new(1, b"__index");
        let k_namecall = crate::value::StrId::new(2, b"__namecall");

        // Initially absent -> negative flags populated.
        assert!(mt.get_str_hint(k_index).is_none());
        assert_ne!(mt.tm_flags.get() & super::TM_FLAG_INDEX, 0);
        assert!(
            mt.get_tm_cached(k_namecall, super::TM_FLAG_NAMECALL)
                .is_nil()
        );
        assert_ne!(mt.tm_flags.get() & super::TM_FLAG_NAMECALL, 0);

        // Insert `__index` -> negative bit cleared, hint caches slot.
        let v1 = Value::Table(crate::value::TableId(7));
        assert!(mt.set(Value::String(k_index), v1, &mut budget).is_ok());
        assert!(mt.get_str_hint(k_index).is_some_and(|v| v.raw_eq(v1)));
        assert_ne!(mt.tm_index_slot.get(), super::TM_SLOT_NONE);

        // Overwrite `__index` to nil via `set_live_str_slot_cached` -> returns nil.
        assert!(mt.set_live_str_slot_cached(k_index, &Value::Nil, None));
        assert!(mt.get_str_hint(k_index).is_none());
        assert_ne!(mt.tm_flags.get() & super::TM_FLAG_INDEX, 0);

        // GC trace marks the nil entry dead; re-inserting must find the new slot.
        mt.trace(false, false, |_| {});
        let v2 = Value::Table(crate::value::TableId(9));
        assert!(mt.set(Value::String(k_index), v2, &mut budget).is_ok());
        assert!(mt.get_str_hint(k_index).is_some_and(|v| v.raw_eq(v2)));

        // Clear resets hint and flags cleanly.
        mt.clear();
        assert!(mt.get_str_hint(k_index).is_none());
        assert!(mt.set(Value::String(k_namecall), v2, &mut budget).is_ok());
        assert!(
            mt.get_tm_cached(k_namecall, super::TM_FLAG_NAMECALL)
                .raw_eq(v2)
        );
    }
}
