//! The heap (plan decision D2): typed arenas per object kind, referenced by
//! plain `u32` indices, with collection only at safepoints.
//!
//! - Each object kind has an [`Arena`]: a `Vec` of objects, a color per
//!   slot and a free list. A reference is a typed index (`TableId`, `FnId`,
//!   ...). There is no generation counter and no liveness check on access.
//! - An arena never shrinks and a freed slot is reset to an empty object of
//!   its kind, so an index always reads *some* object of the right kind.
//!   Memory safety therefore never depends on liveness. Semantic
//!   correctness does, and the rooting rule guarantees it: collection runs
//!   only at safepoints (`gc.rs`, which needs `&mut Core`), and every
//!   reference live across a safepoint is reachable from a root (a stack
//!   slot, the globals, the registry, a frame, a closure, a constant).
//! - Allocation never collects. It charges the [`Budget`] (budget.rs, the
//!   one accounting point) before the object exists, and the sweep credits
//!   it back, so `Budget::used` is exactly the cost (`object_cost`) of the
//!   live objects plus the VM's external buffers.
//!
//! **The collector** is incremental, C++ Luau's tri-color mark with Lua
//! 5.1's weak tables, driven by `gc.rs`:
//!
//! - *Pause*: the first step marks the roots gray.
//! - *Propagate*: each step blackens gray objects until its work limit (in
//!   cost bytes, as C++ `propagatemark` counts them). The mutator runs
//!   between steps. A store into a black object goes through a write
//!   barrier (`table_mut`, `table_set`, `function_mut`, `set_upval`) that
//!   turns the object gray again and queues it on `gray_again` (C++
//!   `luaC_barrierback`). The stack is not barriered: the atomic step
//!   rescans the roots.
//! - *Atomic* (one step): the roots again, everything gray, `gray_again`,
//!   then the weak-table clearing pass and the sweep. The sweep is part of
//!   the atomic step, not incremental as in C++, so a white object is never
//!   reachable between steps: an object is only white-and-dead inside the
//!   atomic step, which the mutator cannot observe (the interner can never
//!   hand out a string that is about to be swept).
//!
//! New objects are allocated white. That is sound because anything they
//! are stored into is either white (traversed later), gray (traversed
//! later) or black (barriered), and anything only the stack holds is
//! marked by the atomic rescan.
//!
//! **Prototypes** are referenced by [`ProtoId`] alone: closures and frames
//! hold the id, never a counted reference. The prototypes themselves are in
//! one [`ProtoTable`] behind an `Arc`, immutable while shared; the
//! interpreter holds a clone of that `Arc` while it runs, so it reads code
//! and constants without a reference count per call. The `protos` arena
//! holds only each prototype's color and cost. The sweep frees a dead
//! prototype's arena slot and credits its cost at once, and lists its id;
//! the table drops the prototype itself at the next point where no frame
//! loop holds the table (`reap_protos`: a load, a full collection from the
//! host), always before the id is handed out again.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};

use crate::budget::Budget;
use crate::bytecode::Proto;
use crate::error::{ErrorKind, Throw, VmResult};
use crate::native::{HostFnId, NativeFn};
use crate::table::{Node, Table, TableError};
use crate::thread::{Exec, Thread};
use crate::userdata::Userdata;
use crate::value::{BufId, FnId, ProtoId, StrId, TableId, ThreadId, UdId, UpvalId, Value};

/// A slot's state for the collector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Color {
    Free,
    /// Allocated, not (yet) reached in the current mark.
    White,
    /// Reached, its references not yet traversed (on a gray list).
    Gray,
    /// Reached and traversed.
    Black,
}

pub(crate) struct Arena<T> {
    items: Vec<T>,
    colors: Vec<Color>,
    free: Vec<u32>,
    live: usize,
    /// Returned for an id that is out of range, which the rooting rules make
    /// impossible; reading it yields an empty object instead of a fault.
    dummy: T,
}

impl<T: Default> Arena<T> {
    fn new() -> Arena<T> {
        Arena {
            items: Vec::new(),
            colors: Vec::new(),
            free: Vec::new(),
            live: 0,
            dummy: T::default(),
        }
    }

    fn alloc(&mut self, value: T) -> Option<u32> {
        if let Some(index) = self.free.pop() {
            let slot = usize::try_from(index).ok()?;
            if let (Some(item), Some(color)) = (self.items.get_mut(slot), self.colors.get_mut(slot))
            {
                *item = value;
                *color = Color::White;
                self.live = self.live.saturating_add(1);
                return Some(index);
            }
            return None;
        }
        let index = u32::try_from(self.items.len()).ok()?;
        self.items.push(value);
        self.colors.push(Color::White);
        self.live = self.live.saturating_add(1);
        Some(index)
    }

    #[inline]
    pub(crate) fn get(&self, id: u32) -> &T {
        self.items.get(id as usize).unwrap_or(&self.dummy)
    }

    /// Mutable access without the write barrier: only the heap's own
    /// barriered accessors and the collector call it.
    #[inline(always)]
    fn get_mut(&mut self, id: u32) -> &mut T {
        if let Some(item) = self.items.get_mut(id as usize) {
            item
        } else {
            Self::reset_dummy(&mut self.dummy)
        }
    }

    #[inline(always)]
    fn get_opt_mut(&mut self, id: u32) -> Option<&mut T> {
        self.items.get_mut(id as usize)
    }

    #[cold]
    #[inline(never)]
    fn reset_dummy(dummy: &mut T) -> &mut T {
        *dummy = T::default();
        dummy
    }

    /// Borrows two distinct slots `a` and `b` mutably without moving either
    /// slot out of the arena.
    #[inline]
    fn get_pair_mut_both(&mut self, a: u32, b: u32) -> Option<(&mut T, &mut T)> {
        let ia = a as usize;
        let ib = b as usize;
        if ia == ib || ia >= self.items.len() || ib >= self.items.len() {
            return None;
        }
        if ia < ib {
            let (left, right) = self.items.split_at_mut_checked(ib)?;
            Some((left.get_mut(ia)?, right.first_mut()?))
        } else {
            let (left, right) = self.items.split_at_mut_checked(ia)?;
            Some((right.first_mut()?, left.get_mut(ib)?))
        }
    }

    /// Borrows `src` immutably and distinct `dst` mutably without moving
    /// either slot out of the arena.
    #[inline]
    fn get_pair_mut(&mut self, src: u32, dst: u32) -> Option<(&T, &mut T)> {
        let s = src as usize;
        let d = dst as usize;
        if s == d || s >= self.items.len() || d >= self.items.len() {
            return None;
        }
        if s < d {
            let (left, right) = self.items.split_at_mut_checked(d)?;
            Some((left.get(s)?, right.first_mut()?))
        } else {
            let (left, right) = self.items.split_at_mut_checked(s)?;
            Some((right.first()?, left.get_mut(d)?))
        }
    }

    pub(crate) fn live(&self) -> usize {
        self.live
    }

    #[inline]
    fn color(&self, id: u32) -> Color {
        self.colors.get(id as usize).copied().unwrap_or(Color::Free)
    }

    #[inline]
    fn set_color(&mut self, id: u32, to: Color) {
        if let Some(color) = self.colors.get_mut(id as usize) {
            *color = to;
        }
    }

    /// White to `to`; returns true if the slot was white.
    #[inline]
    fn mark(&mut self, id: u32, to: Color) -> bool {
        match self.colors.get_mut(id as usize) {
            Some(color) if *color == Color::White => {
                *color = to;
                true
            }
            _ => false,
        }
    }

    /// Black to gray (the write barrier); returns true if it was black.
    #[inline]
    fn regray(&mut self, id: u32) -> bool {
        match self.colors.get_mut(id as usize) {
            Some(color) if *color == Color::Black => {
                *color = Color::Gray;
                true
            }
            _ => false,
        }
    }

    /// Every allocated slot back to white (a cycle abandoned).
    fn whiten(&mut self) {
        for color in &mut self.colors {
            if *color != Color::Free {
                *color = Color::White;
            }
        }
    }

    /// Frees every white slot (`free` resets it and returns its cost) and
    /// whitens every reached one. Returns the slots and bytes freed.
    fn sweep(&mut self, mut free: impl FnMut(u32, &mut T) -> usize) -> (usize, usize) {
        let mut freed = 0usize;
        let mut bytes = 0usize;
        for (index, (item, color)) in self
            .items
            .iter_mut()
            .zip(self.colors.iter_mut())
            .enumerate()
        {
            match *color {
                Color::White => {
                    let index = u32::try_from(index).unwrap_or(u32::MAX);
                    bytes = bytes.saturating_add(free(index, item));
                    *color = Color::Free;
                    if index != u32::MAX {
                        self.free.push(index);
                    }
                    freed = freed.saturating_add(1);
                }
                Color::Gray | Color::Black => *color = Color::White,
                Color::Free => {}
            }
        }
        self.live = self.live.saturating_sub(freed);
        (freed, bytes)
    }

    fn iter_live(&self) -> impl Iterator<Item = &T> {
        self.items
            .iter()
            .zip(self.colors.iter())
            .filter(|(_, c)| **c != Color::Free)
            .map(|(item, _)| item)
    }
}

/// Inline upvalue storage for 0, 1, or 2 captures; 3+ captures spill to a
/// boxed slice, and `Preload*` marks an unpopulated load-time `DUPCLOSURE`
/// template (`nups > 0`, all slots `Nil`) whose backing slice (for 3+
/// captures) is already allocated at load time so `DUPCLOSURE` never
/// allocates when instantiating the template. Uses `Value`'s enum niches so
/// `Upvals` is 32 bytes, `LuaClosure` is 40 bytes, and `Function` stays 48
/// bytes with an unboxed `NativeClosure`.
#[derive(Default)]
pub(crate) enum Upvals {
    #[default]
    Empty,
    One(Value),
    Two([Value; 2]),
    Heap(Box<[Value]>),
    /// Unpopulated `DUPCLOSURE` constant template with 1 nil slot.
    PreloadOne,
    /// Unpopulated `DUPCLOSURE` constant template with 2 nil slots.
    PreloadTwo,
    /// Unpopulated `DUPCLOSURE` constant template with 3+ pre-allocated nil slots.
    PreloadHeap(Box<[Value]>),
}

impl Upvals {
    #[inline]
    pub(crate) fn nil(n: usize) -> Upvals {
        match n {
            0 => Upvals::Empty,
            1 => Upvals::One(Value::Nil),
            2 => Upvals::Two([Value::Nil; 2]),
            _ => Upvals::Heap(vec![Value::Nil; n].into_boxed_slice()),
        }
    }

    #[inline]
    pub(crate) fn preload(nups: u8) -> Upvals {
        match nups {
            0 => Upvals::Empty,
            1 => Upvals::PreloadOne,
            2 => Upvals::PreloadTwo,
            n => Upvals::PreloadHeap(vec![Value::Nil; usize::from(n)].into_boxed_slice()),
        }
    }

    #[inline(always)]
    pub(crate) fn is_preload(&self) -> bool {
        matches!(
            self,
            Upvals::PreloadOne | Upvals::PreloadTwo | Upvals::PreloadHeap(_)
        )
    }

    /// Converts a `Preload*` variant into its live equivalent without
    /// allocating (moving any pre-allocated `Box<[Value]>` in place).
    #[inline(always)]
    pub(crate) fn materialize_preload(&mut self) {
        match self {
            Upvals::PreloadOne => *self = Upvals::One(Value::Nil),
            Upvals::PreloadTwo => *self = Upvals::Two([Value::Nil; 2]),
            Upvals::PreloadHeap(b) => *self = Upvals::Heap(std::mem::take(b)),
            _ => {}
        }
    }

    #[inline(always)]
    pub(crate) fn len(&self) -> usize {
        match self {
            Upvals::Empty => 0,
            Upvals::One(_) | Upvals::PreloadOne => 1,
            Upvals::Two(_) | Upvals::PreloadTwo => 2,
            Upvals::Heap(b) | Upvals::PreloadHeap(b) => b.len(),
        }
    }

    #[inline(always)]
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Upvals::Empty)
    }

    #[inline(always)]
    pub(crate) fn as_slice(&self) -> &[Value] {
        match self {
            Upvals::Empty | Upvals::PreloadOne | Upvals::PreloadTwo | Upvals::PreloadHeap(_) => &[],
            Upvals::One(v) => std::slice::from_ref(v),
            Upvals::Two(vals) => vals,
            Upvals::Heap(b) => b,
        }
    }

    #[inline(always)]
    pub(crate) fn as_mut_slice(&mut self) -> &mut [Value] {
        if self.is_preload() {
            self.materialize_preload();
        }
        match self {
            Upvals::Empty | Upvals::PreloadOne | Upvals::PreloadTwo | Upvals::PreloadHeap(_) => {
                &mut []
            }
            Upvals::One(v) => std::slice::from_mut(v),
            Upvals::Two(vals) => vals,
            Upvals::Heap(b) => b,
        }
    }

    #[inline(always)]
    pub(crate) fn get(&self, i: usize) -> Option<&Value> {
        self.as_slice().get(i)
    }

    #[inline(always)]
    pub(crate) fn get_mut(&mut self, i: usize) -> Option<&mut Value> {
        self.as_mut_slice().get_mut(i)
    }
}

/// A Lua closure: a prototype, its environment and its upvalue slots. A
/// slot holds the captured value itself (by-value capture, `LCT_VAL`) or
/// `Value::UpRef` for a by-reference capture (`LCT_REF`).
#[derive(Default)]
pub(crate) struct LuaClosure {
    pub(crate) proto_id: ProtoId,
    pub(crate) env: TableId,
    pub(crate) upvals: Upvals,
}

/// A host or builtin function.
pub(crate) struct NativeClosure {
    pub(crate) func: NativeFn,
    /// The debug name used in argument errors (C++ `debugname`).
    pub(crate) name: Box<str>,
    /// A builtin's upvalues (C++ `lua_pushcclosure` with `nup > 0`).
    pub(crate) upvals: Box<[Value]>,
}

pub(crate) enum Function {
    Lua(LuaClosure),
    Native(NativeClosure),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(core::mem::size_of::<LuaClosure>() == 40);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(core::mem::size_of::<NativeClosure>() == 48);
const _: () = assert!(core::mem::size_of::<Function>() <= 48);

impl Default for Function {
    fn default() -> Function {
        Function::Lua(LuaClosure::default())
    }
}

/// An upvalue captured by reference: open while its variable is still in a
/// live stack frame (of the named thread), closed once the frame returns.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Upval {
    Open(ThreadId, u32),
    Closed(Value),
}

impl Default for Upval {
    fn default() -> Upval {
        Upval::Closed(Value::Nil)
    }
}

/// Maximum byte length stored inline in [`StrBytes`] without a heap allocation.
pub(crate) const SSO_MAX: usize = 23;

/// String bytes with small-string optimization (<= 23 bytes stored inline;
/// longer strings share an `Arc<[u8]>`).
#[derive(Clone)]
pub(crate) enum StrBytes {
    Inline { len: u8, buf: [u8; SSO_MAX] },
    Heap(Arc<[u8]>),
}

impl Default for StrBytes {
    #[inline]
    fn default() -> StrBytes {
        StrBytes::Inline {
            len: 0,
            buf: [0u8; SSO_MAX],
        }
    }
}

impl StrBytes {
    #[inline]
    pub(crate) fn from_slice(bytes: &[u8]) -> StrBytes {
        if bytes.len() <= SSO_MAX {
            let mut buf = [0u8; SSO_MAX];
            if let Some(dst) = buf.get_mut(..bytes.len()) {
                dst.copy_from_slice(bytes);
            }
            StrBytes::Inline {
                len: bytes.len() as u8,
                buf,
            }
        } else {
            StrBytes::Heap(Arc::from(bytes))
        }
    }

    #[inline(always)]
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match self {
            StrBytes::Inline { len, buf } => buf.get(..usize::from(*len)).unwrap_or(&[]),
            StrBytes::Heap(arc) => arc,
        }
    }
}

impl std::ops::Deref for StrBytes {
    type Target = [u8];

    #[inline(always)]
    fn deref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl AsRef<[u8]> for StrBytes {
    #[inline(always)]
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

#[derive(Default)]
pub(crate) struct StrObj {
    pub(crate) bytes: StrBytes,
    pub(crate) intern_hash: u64,
}

const INTERN_EMPTY_INDEX: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct InternSlot {
    hash: u64,
    id: StrId,
}

impl InternSlot {
    const EMPTY: InternSlot = InternSlot {
        hash: 0,
        id: StrId {
            index: INTERN_EMPTY_INDEX,
            hash: 0,
        },
    };

    #[inline]
    fn is_empty(self) -> bool {
        self.id.index == INTERN_EMPTY_INDEX
    }
}

const SIP_K0: u64 = 0x736f_6d65_7073_6575;
const SIP_K1: u64 = 0x646f_7261_6e64_6f6d;
const SIP_K2: u64 = 0x6c79_6765_6e65_7261;
const SIP_K3: u64 = 0x7465_6462_7974_6573;

#[inline(always)]
fn sipround(v0: &mut u64, v1: &mut u64, v2: &mut u64, v3: &mut u64) {
    *v0 = v0.wrapping_add(*v1);
    *v1 = v1.rotate_left(13) ^ *v0;
    *v0 = v0.rotate_left(32);
    *v2 = v2.wrapping_add(*v3);
    *v3 = v3.rotate_left(16) ^ *v2;
    *v0 = v0.wrapping_add(*v3);
    *v3 = v3.rotate_left(21) ^ *v0;
    *v2 = v2.wrapping_add(*v1);
    *v1 = v1.rotate_left(17) ^ *v2;
    *v2 = v2.rotate_left(32);
}

#[inline(always)]
fn sip_finalize(mut v0: u64, mut v1: u64, mut v2: u64, mut v3: u64, rem: &[u8], len: usize) -> u64 {
    let mut b = (len as u64) << 56;
    for (i, &byte) in rem.iter().enumerate() {
        b |= u64::from(byte) << i.wrapping_mul(8);
    }
    v3 ^= b;
    sipround(&mut v0, &mut v1, &mut v2, &mut v3);
    v0 ^= b;
    v2 ^= 0xff;
    sipround(&mut v0, &mut v1, &mut v2, &mut v3);
    sipround(&mut v0, &mut v1, &mut v2, &mut v3);
    sipround(&mut v0, &mut v1, &mut v2, &mut v3);
    v0 ^ v1 ^ v2 ^ v3
}

/// Per-VM secret-seeded SipHash-1-3 over `bytes`. Preserves cryptographic
/// hash-flood resistance for guest-controlled strings in the internal intern
/// table without altering observable Luau `pairs` ordering (`StrId::hash`
/// remains `luau_string_hash`).
#[inline]
fn intern_hash_bytes(bytes: &[u8], k0: u64, k1: u64) -> u64 {
    let mut v0 = k0 ^ SIP_K0;
    let mut v1 = k1 ^ SIP_K1;
    let mut v2 = k0 ^ SIP_K2;
    let mut v3 = k1 ^ SIP_K3;
    let (blocks, rem) = bytes.as_chunks::<8>();
    for block in blocks {
        let m = u64::from_le_bytes(*block);
        v3 ^= m;
        sipround(&mut v0, &mut v1, &mut v2, &mut v3);
        v0 ^= m;
    }
    sip_finalize(v0, v1, v2, v3, rem, bytes.len())
}

/// Streaming SipHash-1-3 equivalent of [`intern_hash_bytes`], guaranteed
/// bit-for-bit identical across arbitrary chunk boundaries (used by
/// `string.rep` to probe large intern hits without allocating the repeated
/// buffer).
struct InternHasher {
    v0: u64,
    v1: u64,
    v2: u64,
    v3: u64,
    total_len: usize,
    buf: [u8; 8],
    buf_len: usize,
}

impl InternHasher {
    #[inline]
    fn new(k0: u64, k1: u64) -> InternHasher {
        InternHasher {
            v0: k0 ^ SIP_K0,
            v1: k1 ^ SIP_K1,
            v2: k0 ^ SIP_K2,
            v3: k1 ^ SIP_K3,
            total_len: 0,
            buf: [0u8; 8],
            buf_len: 0,
        }
    }

    #[inline(always)]
    fn absorb_word(&mut self, m: u64) {
        self.v3 ^= m;
        sipround(&mut self.v0, &mut self.v1, &mut self.v2, &mut self.v3);
        self.v0 ^= m;
    }

    #[inline]
    fn update(&mut self, mut bytes: &[u8]) {
        self.total_len = self.total_len.wrapping_add(bytes.len());
        if self.buf_len > 0 {
            let need = 8usize.saturating_sub(self.buf_len);
            if bytes.len() < need {
                let end = self.buf_len.saturating_add(bytes.len());
                if let Some(dst) = self.buf.get_mut(self.buf_len..end) {
                    dst.copy_from_slice(bytes);
                }
                self.buf_len = end;
                return;
            }
            if let (Some(src), Some(dst)) = (bytes.get(..need), self.buf.get_mut(self.buf_len..8)) {
                dst.copy_from_slice(src);
            }
            self.absorb_word(u64::from_le_bytes(self.buf));
            self.buf_len = 0;
            bytes = bytes.get(need..).unwrap_or(&[]);
        }
        let (blocks, rem) = bytes.as_chunks::<8>();
        for block in blocks {
            self.absorb_word(u64::from_le_bytes(*block));
        }
        if !rem.is_empty() {
            if let Some(dst) = self.buf.get_mut(..rem.len()) {
                dst.copy_from_slice(rem);
            }
            self.buf_len = rem.len();
        }
    }

    #[inline]
    fn finish(self) -> u64 {
        let rem = self.buf.get(..self.buf_len).unwrap_or(&[]);
        sip_finalize(self.v0, self.v1, self.v2, self.v3, rem, self.total_len)
    }
}

fn random_hash_seed() -> (u64, u64) {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let state = RandomState::new();
    let mut h0 = state.build_hasher();
    h0.write_u64(seq);
    let mut h1 = state.build_hasher();
    h1.write_u64(seq.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xa076_1d64_78bd_642f);
    (h0.finish(), h1.finish())
}

/// Compact open-addressed string intern table storing `(hash, StrId)` with
/// backward-shift deletion (zero tombstones, zero duplicate `Arc<[u8]>` keys,
/// zero re-hashing on grow or GC sweep).
struct InternTable {
    slots: Vec<InternSlot>,
    len: usize,
    k0: u64,
    k1: u64,
}

impl InternTable {
    fn new(seed: Option<(u64, u64)>) -> InternTable {
        let (k0, k1) = seed.unwrap_or_else(random_hash_seed);
        InternTable {
            slots: Vec::new(),
            len: 0,
            k0,
            k1,
        }
    }

    #[inline]
    fn hash(&self, bytes: &[u8]) -> u64 {
        intern_hash_bytes(bytes, self.k0, self.k1)
    }

    #[inline]
    fn get(&self, strings: &Arena<StrObj>, bytes: &[u8], hash: u64) -> Option<StrId> {
        self.get_with(strings, hash, |cand| cand == bytes)
    }

    #[inline]
    fn get_with(
        &self,
        strings: &Arena<StrObj>,
        hash: u64,
        mut matches: impl FnMut(&[u8]) -> bool,
    ) -> Option<StrId> {
        let cap = self.slots.len();
        if cap == 0 {
            return None;
        }
        let mask = cap.wrapping_sub(1);
        let mut pos = (hash as usize) & mask;
        for _ in 0..cap {
            let slot = self.slots.get(pos).copied()?;
            if slot.is_empty() {
                return None;
            }
            if slot.hash == hash && matches(strings.get(slot.id.index).bytes.as_bytes()) {
                return Some(slot.id);
            }
            pos = pos.wrapping_add(1) & mask;
        }
        None
    }

    fn grow(&mut self) {
        let new_cap = self.slots.len().saturating_mul(2).max(64);
        let mut new_slots = vec![InternSlot::EMPTY; new_cap];
        let mask = new_cap.wrapping_sub(1);
        for &slot in &self.slots {
            if slot.is_empty() {
                continue;
            }
            let mut pos = (slot.hash as usize) & mask;
            for _ in 0..new_cap {
                if let Some(dst) = new_slots.get_mut(pos)
                    && dst.is_empty()
                {
                    *dst = slot;
                    break;
                }
                pos = pos.wrapping_add(1) & mask;
            }
        }
        self.slots = new_slots;
    }

    fn insert(&mut self, hash: u64, id: StrId) {
        if self.slots.is_empty()
            || self.len.saturating_mul(10) >= self.slots.len().saturating_mul(7)
        {
            self.grow();
        }
        let cap = self.slots.len();
        let mask = cap.wrapping_sub(1);
        let mut pos = (hash as usize) & mask;
        for _ in 0..cap {
            if let Some(dst) = self.slots.get_mut(pos)
                && dst.is_empty()
            {
                *dst = InternSlot { hash, id };
                self.len = self.len.saturating_add(1);
                return;
            }
            pos = pos.wrapping_add(1) & mask;
        }
    }

    fn remove(&mut self, hash: u64, index: u32) {
        let cap = self.slots.len();
        if cap == 0 {
            return;
        }
        let mask = cap.wrapping_sub(1);
        let mut pos = (hash as usize) & mask;
        let mut found = None;
        for _ in 0..cap {
            let Some(slot) = self.slots.get(pos).copied() else {
                return;
            };
            if slot.is_empty() {
                return;
            }
            if slot.hash == hash && slot.id.index == index {
                found = Some(pos);
                break;
            }
            pos = pos.wrapping_add(1) & mask;
        }
        let Some(mut hole) = found else {
            return;
        };
        let mut cur = hole.wrapping_add(1) & mask;
        for _ in 0..cap {
            let Some(slot) = self.slots.get(cur).copied() else {
                break;
            };
            if slot.is_empty() {
                break;
            }
            let ideal = (slot.hash as usize) & mask;
            if (hole.wrapping_sub(ideal) & mask) < (cur.wrapping_sub(ideal) & mask) {
                if let Some(dst) = self.slots.get_mut(hole) {
                    *dst = slot;
                }
                hole = cur;
            }
            cur = cur.wrapping_add(1) & mask;
        }
        if let Some(dst) = self.slots.get_mut(hole) {
            *dst = InternSlot::EMPTY;
        }
        self.len = self.len.saturating_sub(1);
    }
}

/// Object costs for the memory budget and the collector's work count.
/// They approximate C++'s `sizeof`s; what matters is that `object_cost`
/// gives one fixed answer per object state, so charges and credits match.
const TABLE_BYTES: usize = 64;
const FUNCTION_BYTES: usize = 48;
const UPVAL_BYTES: usize = 32;
const STRING_BYTES: usize = 24;
const PROTO_BYTES: usize = 128;
/// A thread's fixed part. Its stack is an external buffer (budget.rs, rule
/// 4), charged as it grows and credited when the thread dies.
pub(crate) const THREAD_BYTES: usize = 160;
const SLOT_BYTES: usize = 16;

fn table_cost(table: &Table) -> usize {
    TABLE_BYTES.saturating_add(table.capacity_bytes())
}

fn function_cost(function: &Function) -> usize {
    let slots = match function {
        Function::Lua(closure) => closure.upvals.len(),
        Function::Native(native) => native.upvals.len(),
    };
    FUNCTION_BYTES.saturating_add(slots.saturating_mul(SLOT_BYTES))
}

fn string_cost(len: usize) -> usize {
    STRING_BYTES.saturating_add(len)
}

const BUFFER_BYTES: usize = 24;
/// A userdata's fixed part; its payload adds the size the host declared.
const USERDATA_BYTES: usize = 40;

fn userdata_cost(ud: &Userdata) -> usize {
    USERDATA_BYTES.saturating_add(ud.size)
}
/// C++ `MAX_BUFFER_SIZE`.
pub(crate) const MAX_BUFFER_SIZE: usize = 1 << 30;

fn buffer_cost(len: usize) -> usize {
    BUFFER_BYTES.saturating_add(len)
}

/// Every prototype, by id (see the module comment). A slot of a freed
/// prototype is empty once reaped.
#[derive(Clone, Default)]
pub(crate) struct ProtoTable {
    protos: Vec<Proto>,
    empty: Proto,
}

impl ProtoTable {
    #[inline]
    pub(crate) fn get(&self, id: ProtoId) -> &Proto {
        self.protos.get(id.0 as usize).unwrap_or(&self.empty)
    }

    fn put(&mut self, id: u32, proto: Proto) {
        let index = id as usize;
        if self.protos.len() <= index {
            self.protos
                .resize_with(index.saturating_add(1), Proto::default);
        }
        if let Some(slot) = self.protos.get_mut(index) {
            *slot = proto;
        }
    }

    fn reap(&mut self, dead: &mut Vec<u32>) {
        for id in dead.drain(..) {
            if let Some(slot) = self.protos.get_mut(id as usize) {
                *slot = Proto::default();
            }
        }
    }
}

/// What a prototype costs: the header, its code, its inline caches and its constants.
fn proto_bytes(proto: &Proto) -> usize {
    PROTO_BYTES
        .saturating_add(proto.code.len().saturating_mul(4))
        .saturating_add(proto.ic.len().saturating_mul(2))
        .saturating_add(proto.k.len().saturating_mul(SLOT_BYTES))
}

/// What a collection did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollectStats {
    pub tables_freed: usize,
    pub functions_freed: usize,
    pub strings_freed: usize,
    pub upvalues_freed: usize,
    pub protos_freed: usize,
    pub threads_freed: usize,
    pub buffers_freed: usize,
    pub userdata_freed: usize,
}

/// An object on a gray list. Strings are leaves and never gray.
///
/// A thread's traversal (`Thread::trace`) marks its live stack, its
/// frames' closures and its open upvalues, and it then goes on
/// `gray_again` instead of black, because stack stores are not barriered
/// (C++ `traversestack` keeps threads gray for the atomic rescan). In the
/// atomic step it turns black.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GcRef {
    Table(u32),
    Function(u32),
    Upval(u32),
    Proto(u32),
    Thread(u32),
    Userdata(u32),
}

#[inline(always)]
fn set_color(colors: &mut [Color], id: u32, to: Color) {
    if let Some(color) = colors.get_mut(id as usize) {
        *color = to;
    }
}

#[inline(always)]
fn mark_color(colors: &mut [Color], id: u32, to: Color) -> bool {
    match colors.get_mut(id as usize) {
        Some(color) if *color == Color::White => {
            *color = to;
            true
        }
        _ => false,
    }
}

/// Split-borrowed collector coloring state: borrows every arena's `colors`
/// slice and `Gc::gray`, leaving every arena's `items` slice free to traverse
/// in place without bouncing through a scratch buffer.
struct Marker<'a> {
    strings: &'a mut [Color],
    buffers: &'a mut [Color],
    tables: &'a mut [Color],
    functions: &'a mut [Color],
    upvals: &'a mut [Color],
    threads: &'a mut [Color],
    userdata: &'a mut [Color],
    protos: &'a mut [Color],
    gray: &'a mut Vec<GcRef>,
}

impl Marker<'_> {
    #[inline(always)]
    fn mark_string(&mut self, id: StrId) {
        mark_color(self.strings, id.index, Color::Black);
    }

    #[inline(always)]
    fn mark_table(&mut self, id: TableId) {
        if mark_color(self.tables, id.0, Color::Gray) {
            self.gray.push(GcRef::Table(id.0));
        }
    }

    #[inline(always)]
    fn mark_proto(&mut self, id: ProtoId) {
        if mark_color(self.protos, id.0, Color::Gray) {
            self.gray.push(GcRef::Proto(id.0));
        }
    }

    #[inline(always)]
    fn mark_value(&mut self, value: Value) {
        match value {
            Value::String(id) => {
                mark_color(self.strings, id.index, Color::Black);
            }
            Value::Buffer(id) => {
                mark_color(self.buffers, id.0, Color::Black);
            }
            Value::Table(id) => {
                if mark_color(self.tables, id.0, Color::Gray) {
                    self.gray.push(GcRef::Table(id.0));
                }
            }
            Value::Function(id) => {
                if mark_color(self.functions, id.0, Color::Gray) {
                    self.gray.push(GcRef::Function(id.0));
                }
            }
            Value::UpRef(id) => {
                if mark_color(self.upvals, id.0, Color::Gray) {
                    self.gray.push(GcRef::Upval(id.0));
                }
            }
            Value::Thread(id) => {
                if mark_color(self.threads, id.0, Color::Gray) {
                    self.gray.push(GcRef::Thread(id.0));
                }
            }
            Value::Userdata(id) => {
                if mark_color(self.userdata, id.0, Color::Gray) {
                    self.gray.push(GcRef::Userdata(id.0));
                }
            }
            Value::Nil
            | Value::Boolean(_)
            | Value::Number(_)
            | Value::Integer(_)
            | Value::Vector(_)
            | Value::LightUserdata(..) => {}
        }
    }
}

fn table_mode_in<'a>(
    tables: &[Table],
    strings: &'a [StrObj],
    mode_key: Option<StrId>,
    meta: Option<TableId>,
) -> &'a [u8] {
    let (Some(meta), Some(key)) = (meta, mode_key) else {
        return &[];
    };
    let Some(table) = tables.get(meta.0 as usize) else {
        return &[];
    };
    let Value::String(mode) = table.get_str(key) else {
        return &[];
    };
    let Some(obj) = strings.get(mode.index as usize) else {
        return &[];
    };
    let bytes = obj.bytes.as_ref();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes.get(..end).unwrap_or_default()
}

/// The collector's phase (C++ `gcstate`, with the sweep inside the atomic
/// step).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Pause,
    Propagate,
    /// The objects the barrier re-queued during `Propagate`, once. What it
    /// re-queues meanwhile waits for the atomic step, so a mutator that
    /// keeps storing into marked objects cannot keep the cycle from ending
    /// (C++ `GCSpropagateagain`).
    PropagateAgain,
    /// Marking is done except for the atomic step, which runs next.
    Atomic,
}

/// Collector state and pacing (C++ `global_State`'s GC fields).
pub(crate) struct Gc {
    pub(crate) phase: Phase,
    gray: Vec<GcRef>,
    gray_again: Vec<GcRef>,
    /// Weak tables traversed this cycle (C++ `g->weak`).
    weak: Vec<u32>,
    /// A step runs at the next safepoint once `Budget::used` reaches this
    /// (C++ `GCthreshold`; `usize::MAX` while stopped).
    pub(crate) threshold: usize,
    /// C++ `gcgoal`, `gcstepmul` (percent) and `gcstepsize` (bytes).
    pub(crate) goal: i32,
    pub(crate) stepmul: i32,
    pub(crate) stepsize: i32,
    /// `Budget::used` after the last finished cycle.
    pub(crate) live_after_cycle: usize,
    pub(crate) cycles: usize,
    pub(crate) last_stats: CollectStats,
}

/// The `LUA_ERRMEM` message, the first string every VM interns
/// (`Core::with_limits_bare`), so its handle is known without the heap.
pub(crate) const MEMORY_ERROR_MESSAGE: StrId = StrId::new(0, MEMORY_ERROR_TEXT);
/// Its text (C++ `memerrmsg`).
pub(crate) const MEMORY_ERROR_TEXT: &[u8] = b"not enough memory";

/// Maximum recycled coroutine `Exec` buffer sets retained in `Heap::exec_pool`.
const EXEC_POOL_CAP: usize = 64;
/// Maximum retained capacity (per `Vec`) for pooled `Exec` buffers.
const EXEC_POOL_MAX_VEC_CAP: usize = 1024;
/// Power-of-two table hash-node pool buckets: `1, 2, 4, 8, 16, 32`.
const NODE_POOL_BUCKETS: usize = 6;
const MAX_POOLED_NODES: usize = 1 << (NODE_POOL_BUCKETS - 1);
const NODE_POOL_CAP: usize = 512;
/// Exact small table array-capacity pool buckets: `1..=16`.
const ARRAY_POOL_BUCKETS: usize = 16;
const MAX_POOLED_ARRAY: usize = ARRAY_POOL_BUCKETS;
const ARRAY_POOL_CAP: usize = 512;

/// Bounded pools of swept table hash-node slices (`1, 2, 4, 8, 16, 32`) and
/// cleared array `Vec`s (`cap = 1..=16`), boxed out of `Heap` to keep `Core`
/// field offsets compact.
#[derive(Default)]
struct TablePools {
    nodes: [Vec<Box<[Node]>>; NODE_POOL_BUCKETS],
    arrays: [Vec<Vec<Value>>; ARRAY_POOL_BUCKETS],
}

fn prepare_exec_for_pool(mut exec: Exec) -> Option<Exec> {
    exec.stack.clear();
    if exec.stack.capacity() > EXEC_POOL_MAX_VEC_CAP {
        exec.stack = Vec::new();
    }
    exec.frames.clear_for_pool(EXEC_POOL_MAX_VEC_CAP);
    exec.open_upvals.clear();
    if exec.open_upvals.capacity() > EXEC_POOL_MAX_VEC_CAP {
        exec.open_upvals = Vec::new();
    }
    exec.top = 0;
    exec.pc = 0;
    exec.c_calls = 0;
    exec.base_c_calls = 0;
    exec.epoch = 0;
    exec.resume_calls = 0;
    exec.ci_overflow = false;
    exec.globals = TableId::default();
    if exec.stack.capacity() > 0 {
        Some(exec)
    } else {
        None
    }
}

pub(crate) struct Heap {
    pub(crate) tables: Arena<Table>,
    pub(crate) functions: Arena<Function>,
    pub(crate) upvals: Arena<Upval>,
    pub(crate) strings: Arena<StrObj>,
    /// Each live prototype's color and cost; the prototypes are in
    /// `proto_table` (see the module comment).
    pub(crate) protos: Arena<usize>,
    proto_table: Arc<ProtoTable>,
    /// Prototypes the sweep freed that `proto_table` still holds.
    dead_protos: Vec<u32>,
    threads: Arena<Thread>,
    /// Buffer objects. They hold no references, so the collector treats
    /// them as leaves, like strings.
    pub(crate) buffers: Arena<Vec<u8>>,
    pub(crate) userdata: Arena<Userdata>,
    interned: InternTable,
    /// The one accounting point (budget.rs).
    pub(crate) budget: Budget,
    pub(crate) gc: Gc,
    /// `Limits::max_string_bytes`: `intern` refuses longer strings.
    pub(crate) string_limit: usize,
    /// The interned `"__mode"`, read from a table's metatable when it is
    /// traversed (C++ `gettablemode`).
    mode_key: Option<StrId>,
    /// Per host entry (`HostFnId`): whether its natives' data names host
    /// state the host releases (hosted.rs).
    host_owned: Vec<bool>,
    /// `(entry, data)` of every freed native whose entry owns its data, in
    /// the order the sweep freed them, until the host takes them
    /// (`take_freed_natives`).
    freed_natives: Vec<(HostFnId, u32)>,
    /// The payload key of every freed userdata that had one, until the
    /// host takes them (`take_freed_userdata`).
    freed_userdata: Vec<u64>,
    /// Bounded pool of cleared coroutine `Exec` buffers recycled from swept
    /// or closed threads (drained on `full_gc` and OOM).
    exec_pool: Vec<Exec>,
    /// Bounded pools of swept table backing buffers for unlimited VMs
    /// (drained on `full_gc`, OOM, and `set_memory_limit`).
    table_pools: Box<TablePools>,
}

impl Heap {
    #[cfg(test)]
    pub(crate) fn new(memory_limit: Option<usize>, string_limit: usize) -> Heap {
        Heap::new_with_seed(memory_limit, string_limit, None)
    }

    pub(crate) fn new_with_seed(
        memory_limit: Option<usize>,
        string_limit: usize,
        hash_seed: Option<(u64, u64)>,
    ) -> Heap {
        Heap {
            tables: Arena::new(),
            functions: Arena::new(),
            upvals: Arena::new(),
            strings: Arena::new(),
            protos: Arena::new(),
            proto_table: Arc::default(),
            dead_protos: Vec::new(),
            threads: Arena::new(),
            buffers: Arena::new(),
            userdata: Arena::new(),
            interned: InternTable::new(hash_seed),
            budget: Budget::new(memory_limit),
            gc: Gc {
                phase: Phase::Pause,
                gray: Vec::new(),
                gray_again: Vec::new(),
                weak: Vec::new(),
                threshold: 0,
                goal: 200,
                stepmul: 200,
                stepsize: 1 << 10,
                live_after_cycle: 0,
                cycles: 0,
                last_stats: CollectStats::default(),
            },
            string_limit,
            mode_key: None,
            host_owned: Vec::new(),
            freed_natives: Vec::new(),
            freed_userdata: Vec::new(),
            exec_pool: Vec::new(),
            table_pools: Box::default(),
        }
    }

    /// Marks whether natives of host entry `id` own their data.
    pub(crate) fn set_host_owned(&mut self, id: HostFnId, owns_data: bool) {
        let index = id.index();
        if self.host_owned.len() <= index {
            self.host_owned.resize(index.saturating_add(1), false);
        }
        if let Some(flag) = self.host_owned.get_mut(index) {
            *flag = owns_data;
        }
    }

    /// The freed natives the host has not taken yet; taking empties the
    /// list, so each one is handed out exactly once.
    #[inline]
    pub(crate) fn has_freed_natives(&self) -> bool {
        !self.freed_natives.is_empty()
    }

    pub(crate) fn take_freed_natives(&mut self) -> Vec<(HostFnId, u32)> {
        std::mem::take(&mut self.freed_natives)
    }

    /// As `take_freed_natives`, keeping the list's storage.
    pub(crate) fn drain_freed_natives(&mut self) -> std::vec::Drain<'_, (HostFnId, u32)> {
        self.freed_natives.drain(..)
    }

    #[inline]
    pub(crate) fn has_freed_userdata(&self) -> bool {
        !self.freed_userdata.is_empty()
    }

    /// The payload keys of the userdata freed since the last call; each
    /// key is handed out exactly once.
    pub(crate) fn take_freed_userdata(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.freed_userdata)
    }

    pub(crate) fn set_mode_key(&mut self, key: StrId) {
        self.mode_key = Some(key);
    }

    /// Bytes in use (C++ `totalbytes`).
    pub(crate) fn total_bytes(&self) -> usize {
        self.budget.used()
    }

    /// Monotonic counter bumped on every successful allocation or table growth.
    #[inline(always)]
    pub(crate) fn alloc_epoch(&self) -> u64 {
        self.budget.alloc_epoch()
    }

    /// Fails with the memory error if `bytes` more would pass the budget,
    /// without charging them: for temporary buffers (budget.rs, rule 3).
    pub(crate) fn check_alloc(&self, bytes: usize) -> VmResult<()> {
        self.budget.check(bytes).map_err(|_| self.memory_error())
    }

    /// Charges a VM buffer outside the arenas (budget.rs, rule 4).
    pub(crate) fn charge_external(&mut self, bytes: usize) -> VmResult<()> {
        if self.budget.charge_external(bytes).is_err() {
            self.drain_pools();
            return Err(self.memory_error());
        }
        Ok(())
    }

    fn charge(&mut self, bytes: usize) -> VmResult<()> {
        if self.budget.charge(bytes).is_err() {
            self.drain_pools();
            return Err(self.memory_error());
        }
        Ok(())
    }

    /// Pops a cleared, pre-allocated coroutine `Exec` from the pool, if any.
    #[inline]
    pub(crate) fn take_pooled_exec(&mut self) -> Exec {
        self.exec_pool.pop().unwrap_or_default()
    }

    /// Clears and returns an `Exec`'s buffers to the bounded pool (keeping
    /// capacities `<= EXEC_POOL_MAX_VEC_CAP`). Disabled whenever a memory
    /// limit is active so credited stacks are freed immediately instead of
    /// staying retained outside the budget.
    pub(crate) fn recycle_exec(&mut self, exec: Exec) {
        if !self.budget.has_limit()
            && self.exec_pool.len() < EXEC_POOL_CAP
            && let Some(recycled) = prepare_exec_for_pool(exec)
        {
            self.exec_pool.push(recycled);
        }
    }

    /// Releases all pooled `Exec` and table buffers (`full_gc`, OOM), keeping
    /// outer vector capacities when unlimited so subsequent sweeps never allocate.
    pub(crate) fn drain_pools(&mut self) {
        self.exec_pool.clear();
        for pool in &mut self.table_pools.nodes {
            pool.clear();
        }
        for pool in &mut self.table_pools.arrays {
            pool.clear();
        }
    }

    /// Reserves capacity for the coroutine `Exec` pool outside GC (called when
    /// creating a coroutine on an unlimited VM, never during VM startup or GC
    /// sweep).
    #[inline]
    pub(crate) fn reserve_exec_pool(&mut self) {
        if !self.budget.has_limit() && self.exec_pool.capacity() < EXEC_POOL_CAP {
            self.exec_pool
                .reserve_exact(EXEC_POOL_CAP.saturating_sub(self.exec_pool.len()));
        }
    }

    /// Drops all pooled `Exec` and table buffers and their outer vector
    /// allocations (called when installing a memory limit).
    pub(crate) fn drop_pools(&mut self) {
        self.exec_pool = Vec::new();
        *self.table_pools = TablePools::default();
    }

    #[inline]
    fn take_pooled_nodes(&mut self, len: usize) -> Option<Box<[Node]>> {
        if len == 0 || !len.is_power_of_two() || len > MAX_POOLED_NODES {
            return None;
        }
        let pool = self
            .table_pools
            .nodes
            .get_mut(len.trailing_zeros() as usize)?;
        if let Some(buf) = pool.pop() {
            return Some(buf);
        }
        if !self.budget.has_limit() && pool.capacity() < NODE_POOL_CAP {
            pool.reserve_exact(NODE_POOL_CAP);
        }
        None
    }

    #[inline]
    fn take_pooled_array(&mut self, len: usize) -> Option<Vec<Value>> {
        if len == 0 || len > MAX_POOLED_ARRAY {
            return None;
        }
        let pool = self.table_pools.arrays.get_mut(len.wrapping_sub(1))?;
        if let Some(buf) = pool.pop() {
            return Some(buf);
        }
        if !self.budget.has_limit() && pool.capacity() < ARRAY_POOL_CAP {
            pool.reserve_exact(ARRAY_POOL_CAP);
        }
        None
    }

    /// Trims excess `Exec` buffer capacity on all parked threads so enabling a
    /// memory limit leaves no uncharged pooled capacity on checked-out stacks.
    pub(crate) fn shrink_thread_stacks(&mut self) {
        for (thread, color) in self
            .threads
            .items
            .iter_mut()
            .zip(self.threads.colors.iter())
        {
            if *color != Color::Free {
                thread.exec.stack.shrink_to_fit();
                thread.exec.frames.shrink_to_fit();
                thread.exec.open_upvals.shrink_to_fit();
            }
        }
    }

    /// The `LUA_ERRMEM` error. Its message string is preallocated at VM
    /// creation (C++ keeps it in `memerrmsg`) so raising it never allocates.
    pub(crate) fn memory_error(&self) -> Throw {
        Throw {
            value: Value::String(MEMORY_ERROR_MESSAGE),
            kind: ErrorKind::Memory,
        }
    }

    /// A new empty table with room for `narray` array and `nhash` hash
    /// entries (each clamped to `MAXSIZE`), charged before it is built.
    pub(crate) fn new_table(&mut self, narray: usize, nhash: usize) -> VmResult<TableId> {
        let arr_len = narray.min(crate::table::MAXSIZE);
        let nodes_len = Table::node_len_for(nhash);
        let cost = TABLE_BYTES.saturating_add(Table::capacity_for(narray, nhash));
        self.charge(cost)?;
        let array = if arr_len == 0 {
            Vec::new()
        } else if let Some(mut buf) = self.take_pooled_array(arr_len) {
            buf.resize(arr_len, Value::Nil);
            buf
        } else {
            vec![Value::Nil; arr_len]
        };
        let nodes = if nodes_len == 0 {
            Box::default()
        } else if let Some(mut buf) = self.take_pooled_nodes(nodes_len) {
            buf.fill(Node::default());
            buf
        } else {
            vec![Node::default(); nodes_len].into_boxed_slice()
        };
        self.insert_table(Table::from_parts(array, nodes), cost)
    }

    /// A copy of `source` (DUPTABLE), charged before it is built.
    pub(crate) fn clone_table(&mut self, source: TableId) -> VmResult<TableId> {
        let (cost, arr_len, nodes_len) = {
            let tbl = self.tables.get(source.0);
            (table_cost(tbl), tbl.array().len(), tbl.nodes().len())
        };
        self.charge(cost)?;
        let array = self.take_pooled_array(arr_len);
        let nodes = self.take_pooled_nodes(nodes_len);
        let copy = self.tables.get(source.0).clone_with_buffers(array, nodes);
        self.insert_table(copy, cost)
    }

    /// Puts an already-charged table in the arena; refunds `cost` if the arena
    /// is full.
    fn insert_table(&mut self, table: Table, cost: usize) -> VmResult<TableId> {
        match self.tables.alloc(table) {
            Some(id) => Ok(TableId(id)),
            None => {
                self.budget.credit(cost);
                Err(self.memory_error())
            }
        }
    }

    pub(crate) fn new_function(&mut self, function: Function) -> VmResult<FnId> {
        let cost = function_cost(&function);
        self.charge(cost)?;
        match self.functions.alloc(function) {
            Some(id) => Ok(FnId(id)),
            None => {
                self.budget.credit(cost);
                Err(self.memory_error())
            }
        }
    }

    pub(crate) fn new_upval(&mut self, upval: Upval) -> VmResult<UpvalId> {
        self.charge(UPVAL_BYTES)?;
        match self.upvals.alloc(upval) {
            Some(id) => Ok(UpvalId(id)),
            None => {
                self.budget.credit(UPVAL_BYTES);
                Err(self.memory_error())
            }
        }
    }

    /// Adds a prototype. The table is copied if a frame loop holds it,
    /// which a load never meets: loads run at the driver, outside the loop.
    pub(crate) fn new_proto(&mut self, proto: Proto) -> VmResult<ProtoId> {
        let cost = proto_bytes(&proto);
        self.charge(cost)?;
        let table = Arc::make_mut(&mut self.proto_table);
        // Dead slots first: the arena may hand one of them out now.
        table.reap(&mut self.dead_protos);
        let Some(id) = self.protos.alloc(cost) else {
            self.budget.credit(cost);
            return Err(self.memory_error());
        };
        table.put(id, proto);
        Ok(ProtoId(id))
    }

    /// The prototype `id` (an empty one for an id that is not live, which
    /// the rooting rules make impossible).
    #[inline]
    pub(crate) fn proto(&self, id: ProtoId) -> &Proto {
        self.proto_table.get(id)
    }

    /// The prototype table, for a frame loop to hold while it runs.
    #[inline]
    pub(crate) fn proto_table(&self) -> &Arc<ProtoTable> {
        &self.proto_table
    }

    /// Drops the prototypes the sweep freed, if no frame loop holds the
    /// table now.
    pub(crate) fn reap_protos(&mut self) {
        if self.dead_protos.is_empty() {
            return;
        }
        if let Some(table) = Arc::get_mut(&mut self.proto_table) {
            table.reap(&mut self.dead_protos);
        }
    }

    /// A thread, charged before it exists: its fixed part, and its initial
    /// stack as an external buffer.
    pub(crate) fn new_thread(&mut self, thread: Thread) -> VmResult<ThreadId> {
        let stack = thread.stack_bytes();
        self.charge(THREAD_BYTES)?;
        if let Err(throw) = self.charge_external(stack) {
            self.budget.credit(THREAD_BYTES);
            return Err(throw);
        }
        match self.threads.alloc(thread) {
            Some(id) => Ok(ThreadId(id)),
            None => {
                self.budget.credit(THREAD_BYTES);
                self.budget.credit_external(stack);
                Err(self.memory_error())
            }
        }
    }

    #[inline]
    pub(crate) fn thread(&self, id: ThreadId) -> &Thread {
        self.threads.get(id.0)
    }

    /// A thread's parked state, status and links. No write barrier: a
    /// thread is never black while the mutator runs (`GcRef`).
    #[inline]
    pub(crate) fn thread_mut(&mut self, id: ThreadId) -> &mut Thread {
        self.threads.get_mut(id.0)
    }

    /// Borrows two distinct threads mutably in one arena lookup for fast
    /// coroutine switches.
    #[inline]
    pub(crate) fn thread_pair_mut(
        &mut self,
        a: ThreadId,
        b: ThreadId,
    ) -> Option<(&mut Thread, &mut Thread)> {
        self.threads.get_pair_mut_both(a.0, b.0)
    }

    /// The bytes of every parked thread's stack (`Core::accounting_drift`).
    pub(crate) fn thread_stack_bytes(&self) -> usize {
        self.threads
            .iter_live()
            .map(Thread::stack_bytes)
            .fold(0, usize::saturating_add)
    }

    /// Returns the bytes of a thread stack that was dropped or shrunk.
    pub(crate) fn credit_external(&mut self, bytes: usize) {
        self.budget.credit_external(bytes);
    }

    /// Interns a string. Every Luau string is interned, so equal strings
    /// have equal ids.
    pub(crate) fn intern(&mut self, bytes: &[u8]) -> VmResult<StrId> {
        let intern_hash = self.interned.hash(bytes);
        self.intern_with_hash(bytes, intern_hash)
    }

    /// Interns `bytes` using an already-computed `InternTable` hash (so
    /// callers such as `string.rep` that probed [`Heap::find_interned_rep`]
    /// avoid hashing large buffers a second time on a miss).
    pub(crate) fn intern_with_hash(&mut self, bytes: &[u8], intern_hash: u64) -> VmResult<StrId> {
        if let Some(id) = self.interned.get(&self.strings, bytes, intern_hash) {
            return Ok(id);
        }
        if bytes.len() > self.string_limit {
            return Err(self.memory_error());
        }
        let cost = string_cost(bytes.len());
        self.charge(cost)?;
        let stored = StrBytes::from_slice(bytes);
        let Some(index) = self
            .strings
            .alloc(StrObj {
                bytes: stored,
                intern_hash,
            })
            .filter(|&index| index != INTERN_EMPTY_INDEX)
        else {
            self.budget.credit(cost);
            return Err(self.memory_error());
        };
        let id = StrId::new(index, bytes);
        self.interned.insert(intern_hash, id);
        Ok(id)
    }

    /// Probes the intern table for `n` repetitions of `sid` (with total length
    /// `total == pat.len() * n >= 4096`) without allocating the repeated buffer.
    /// Returns `Ok(id)` on an intern hit, or `Err(hash)` with the exact
    /// SipHash-1-3 digest so the caller can insert without re-hashing.
    pub(crate) fn find_interned_rep(
        &self,
        sid: StrId,
        n: usize,
        total: usize,
    ) -> Result<StrId, u64> {
        let pat = self.str_bytes(sid);
        let pat_len = pat.len();
        let mut hasher = InternHasher::new(self.interned.k0, self.interned.k1);
        if pat_len == 0 || n == 0 {
            return Err(hasher.finish());
        }
        if pat_len <= 2048 {
            const TILE_CAP: usize = 4096;
            let copies_per_tile = TILE_CAP.checked_div(pat_len).unwrap_or(1).min(n).max(1);
            let tile_len = pat_len.saturating_mul(copies_per_tile);
            let mut tile = [0u8; TILE_CAP];
            if let Some(dst) = tile.get_mut(..pat_len) {
                dst.copy_from_slice(pat);
            }
            let mut filled = pat_len;
            while filled < tile_len {
                let copy = filled.min(tile_len.saturating_sub(filled));
                if let Some((head, tail)) = tile.split_at_mut_checked(filled)
                    && let (Some(src), Some(dst)) = (head.get(..copy), tail.get_mut(..copy))
                {
                    dst.copy_from_slice(src);
                }
                filled = filled.saturating_add(copy);
            }
            let full_tiles = n.checked_div(copies_per_tile).unwrap_or(0);
            let rem_copies = n.checked_rem(copies_per_tile).unwrap_or(0);
            let rem_len = rem_copies.saturating_mul(pat_len);
            let tile_slice = tile.get(..tile_len).unwrap_or(&[]);
            let rem_slice = tile.get(..rem_len).unwrap_or(&[]);
            for _ in 0..full_tiles {
                hasher.update(tile_slice);
            }
            if !rem_slice.is_empty() {
                hasher.update(rem_slice);
            }
            let hash = hasher.finish();
            self.interned
                .get_with(&self.strings, hash, |cand| {
                    if cand.len() != total {
                        return false;
                    }
                    let mut chunks = cand.chunks_exact(tile_len);
                    chunks.by_ref().all(|c| c == tile_slice) && chunks.remainder() == rem_slice
                })
                .ok_or(hash)
        } else {
            for _ in 0..n {
                hasher.update(pat);
            }
            let hash = hasher.finish();
            self.interned
                .get_with(&self.strings, hash, |cand| {
                    if cand.len() != total {
                        return false;
                    }
                    let mut chunks = cand.chunks_exact(pat_len);
                    chunks.by_ref().all(|c| c == pat) && chunks.remainder().is_empty()
                })
                .ok_or(hash)
        }
    }

    /// A zero-filled buffer of `len` bytes. The caller checks
    /// [`MAX_BUFFER_SIZE`] first (it raises a different error); the whole
    /// cost is charged before the bytes are allocated.
    pub(crate) fn new_buffer(&mut self, len: usize) -> VmResult<BufId> {
        let cost = buffer_cost(len);
        self.charge(cost)?;
        match self.buffers.alloc(vec![0; len]) {
            Some(id) => Ok(BufId(id)),
            None => {
                self.budget.credit(cost);
                Err(self.memory_error())
            }
        }
    }

    /// A new userdata; charges its whole cost first (budget.rs, rule 1).
    pub(crate) fn new_userdata(&mut self, ud: Userdata) -> VmResult<UdId> {
        let cost = userdata_cost(&ud);
        self.charge(cost)?;
        match self.userdata.alloc(ud) {
            Some(id) => Ok(UdId(id)),
            None => {
                self.budget.credit(cost);
                Err(self.memory_error())
            }
        }
    }

    #[inline]
    pub(crate) fn userdata(&self, id: UdId) -> &Userdata {
        self.userdata.get(id.0)
    }

    /// Sets a userdata's metatable, behind the write barrier.
    pub(crate) fn set_userdata_meta(&mut self, id: UdId, meta: Option<TableId>) {
        self.barrier(GcRef::Userdata(id.0));
        self.userdata.get_mut(id.0).meta = meta;
    }

    #[inline]
    pub(crate) fn buffer(&self, id: BufId) -> &[u8] {
        self.buffers.get(id.0)
    }

    /// A buffer's bytes, to write. Buffers reference nothing, so stores
    /// into them need no write barrier.
    #[inline]
    pub(crate) fn buffer_mut(&mut self, id: BufId) -> &mut [u8] {
        self.buffers.get_mut(id.0)
    }

    /// Copies bytes `src` of buffer `source` to `dst_start` in `target`
    /// with no intermediate copy: a distinct target is moved out while the
    /// bytes are copied. Ranges that do not fit copy nothing; callers
    /// check bounds first.
    pub(crate) fn copy_buffer(
        &mut self,
        source: BufId,
        src: std::ops::Range<usize>,
        target: BufId,
        dst_start: usize,
    ) {
        let len = src.len();
        if source == target {
            let buffer = self.buffers.get_mut(target.0);
            if src.end <= buffer.len() && dst_start.saturating_add(len) <= buffer.len() {
                buffer.copy_within(src, dst_start);
            }
            return;
        }
        let mut out = std::mem::take(self.buffers.get_mut(target.0));
        if let (Some(from), Some(to)) = (
            self.buffers.get(source.0).get(src),
            out.get_mut(dst_start..dst_start.saturating_add(len)),
        ) {
            to.copy_from_slice(from);
        }
        *self.buffers.get_mut(target.0) = out;
    }

    /// Interns the bytes `range` of a buffer (all of it for `None`) without
    /// copying them first: the buffer is moved out while the string is made.
    pub(crate) fn intern_buffer_slice(
        &mut self,
        id: BufId,
        range: Option<std::ops::Range<usize>>,
    ) -> VmResult<StrId> {
        let buffer = std::mem::take(self.buffers.get_mut(id.0));
        let bytes = match range {
            Some(range) => buffer.get(range).unwrap_or_default(),
            None => &buffer,
        };
        let result = self.intern(bytes);
        *self.buffers.get_mut(id.0) = buffer;
        result
    }

    #[inline]
    pub(crate) fn str_bytes(&self, id: StrId) -> &[u8] {
        self.strings.get(id.index).bytes.as_bytes()
    }

    /// The bytes of a string, cheap to clone (inline for SSO strings,
    /// `Arc::clone` for longer ones), for code that calls back into the VM
    /// while it reads them.
    #[inline]
    pub(crate) fn str_rc(&self, id: StrId) -> StrBytes {
        self.strings.get(id.index).bytes.clone()
    }

    #[inline]
    pub(crate) fn table(&self, id: TableId) -> &Table {
        self.tables.get(id.0)
    }

    /// A table for an in-place change (a value, the metatable, a flag).
    /// Passes the write barrier; the table cannot grow through it
    /// (`table_set` and `table_resize_array` do that).
    #[inline]
    pub(crate) fn table_mut(&mut self, id: TableId) -> &mut Table {
        self.barrier(GcRef::Table(id.0));
        self.tables.get_mut(id.0)
    }

    /// A raw store, with the write barrier and the growth charged.
    #[inline]
    pub(crate) fn table_set(
        &mut self,
        id: TableId,
        key: Value,
        value: Value,
    ) -> Result<(), TableError> {
        let Heap { tables, budget, .. } = self;
        tables.get_mut(id.0).set(key, value, budget)?;
        if value.is_collectable() || key.is_collectable() {
            self.barrier(GcRef::Table(id.0));
        }
        Ok(())
    }

    /// Store `val` into an existing slot of `key` in table `id` when writable
    /// and either non-nil or metatable-free, past the write barrier.
    #[inline(always)]
    pub(crate) fn table_set_live_slot(&mut self, id: TableId, key: Value, val: &Value) -> bool {
        if self
            .tables
            .get_opt_mut(id.0)
            .is_some_and(|t| t.set_live_slot(key, val))
        {
            if val.is_collectable() {
                self.barrier(GcRef::Table(id.0));
            }
            true
        } else {
            false
        }
    }

    /// Direct 0-based array in-place store (`SETTABLE`/`SETTABLEN`), past the
    /// write barrier.
    #[inline(always)]
    pub(crate) fn table_set_live_array_slot(
        &mut self,
        id: TableId,
        idx0: usize,
        val: &Value,
    ) -> bool {
        if self
            .tables
            .get_opt_mut(id.0)
            .is_some_and(|t| t.set_live_array_slot(idx0, val))
        {
            if val.is_collectable() {
                self.barrier(GcRef::Table(id.0));
            }
            true
        } else {
            false
        }
    }

    /// Direct 0-based raw array slot write (`table.insert`, `table.remove`,
    /// `table.pack`), past the write barrier and keeping `aboundary` exact.
    #[inline(always)]
    pub(crate) fn table_set_array_slot(&mut self, id: TableId, idx0: usize, val: Value) -> bool {
        if self
            .tables
            .get_opt_mut(id.0)
            .is_some_and(|t| t.set_array_slot(idx0, val))
        {
            if val.is_collectable() {
                self.barrier(GcRef::Table(id.0));
            }
            true
        } else {
            false
        }
    }

    /// Fill every array slot of `id` with `val` (`table.create`), keeping
    /// `aboundary` and `has_gc_array` exact.
    #[inline]
    pub(crate) fn table_fill_array(&mut self, id: TableId, val: Value) {
        if val.is_collectable() {
            self.barrier(GcRef::Table(id.0));
        }
        self.tables.get_mut(id.0).fill_array(val);
    }

    /// Direct contiguous array slice write (`SETLIST`), past the write barrier
    /// and preserving `aboundary` for dense fills.
    pub(crate) fn table_set_array_range(
        &mut self,
        id: TableId,
        start: usize,
        src: &[Value],
    ) -> bool {
        if let Some(any_gc) = self.tables.get_mut(id.0).set_array_range(start, src) {
            if any_gc {
                self.barrier(GcRef::Table(id.0));
            }
            true
        } else {
            false
        }
    }

    /// Write a string key into slot 0 of a freshly created 1-node table
    /// (`table.pack`), past the write barrier.
    #[inline]
    pub(crate) fn table_set_fresh_str_node(&mut self, id: TableId, key: StrId, val: Value) -> bool {
        if self
            .tables
            .get_opt_mut(id.0)
            .is_some_and(|t| t.set_fresh_str_node(key, val))
        {
            self.barrier(GcRef::Table(id.0));
            true
        } else {
            false
        }
    }

    /// Store `val` into an existing string key slot (`SETTABLEKS`), with a
    /// per-instruction inline slot cache and collectability-gated barrier.
    #[inline(always)]
    pub(crate) fn table_set_live_str_slot_cached(
        &mut self,
        id: TableId,
        key: StrId,
        val: &Value,
        cache: Option<&AtomicU16>,
    ) -> bool {
        if self
            .tables
            .get_opt_mut(id.0)
            .is_some_and(|t| t.set_live_str_slot_cached(key, val, cache))
        {
            if val.is_collectable() {
                self.barrier(GcRef::Table(id.0));
            }
            true
        } else {
            false
        }
    }

    /// Copies `len` array slots from `src[src_start..]` to `dst[dst_start..]`
    /// in one slice blit, preserving `aboundary` and gating the barrier on
    /// cross-table collectable arrays.
    pub(crate) fn copy_table_array_slice(
        &mut self,
        src: TableId,
        src_start: usize,
        dst: TableId,
        dst_start: usize,
        len: usize,
    ) -> bool {
        if len == 0 {
            return true;
        }
        if src == dst {
            return self
                .tables
                .get_mut(dst.0)
                .copy_array_within(src_start, dst_start, len);
        }
        let Some((src_tbl, dst_tbl)) = self.tables.get_pair_mut(src.0, dst.0) else {
            return false;
        };
        let src_has_gc = src_tbl.has_gc_array;
        if dst_tbl.copy_array_from(dst_start, src_tbl, src_start, len) {
            if self.gc.phase != Phase::Pause && src_has_gc {
                self.barrier_in_cycle(GcRef::Table(dst.0));
            }
            return true;
        }
        false
    }

    /// C++ `luaH_resizearray`, with the growth charged.
    pub(crate) fn table_resize_array(
        &mut self,
        id: TableId,
        size: usize,
    ) -> Result<(), TableError> {
        self.barrier(GcRef::Table(id.0));
        let Heap { tables, budget, .. } = self;
        tables.get_mut(id.0).resize_array(size, budget)
    }

    /// Swaps two array slots inside `id` without a write barrier: permuting
    /// values already held by one table introduces no new GC references.
    #[inline]
    pub(crate) fn table_swap_array(&mut self, id: TableId, i: usize, j: usize) {
        self.tables.get_mut(id.0).swap_array(i, j);
    }

    /// Split-borrows `&mut table.array[..n]` alongside `&Arena<StrObj>` for
    /// in-place permutation (`table.sort`) with no write barrier.
    #[inline]
    pub(crate) fn table_array_for_sort(
        &mut self,
        id: TableId,
        n: usize,
    ) -> Option<(&mut [Value], &Arena<StrObj>)> {
        let Heap {
            tables, strings, ..
        } = self;
        let slice = tables.get_mut(id.0).array_prefix_mut_for_permute(n)?;
        Some((slice, strings))
    }

    #[inline]
    pub(crate) fn function(&self, id: FnId) -> &Function {
        self.functions.get(id.0)
    }

    /// A function for an in-place change (upvalue slots, environment).
    /// Passes the write barrier.
    #[inline]
    pub(crate) fn function_mut(&mut self, id: FnId) -> &mut Function {
        self.barrier(GcRef::Function(id.0));
        self.functions.get_mut(id.0)
    }

    /// A function for an in-place change whose barrier is gated on `barrier`
    /// (e.g., storing a value that may or may not be collectable, or clearing
    /// a non-GC flag like `preload`).
    #[inline]
    pub(crate) fn function_mut_if(&mut self, id: FnId, barrier: bool) -> &mut Function {
        if barrier {
            self.barrier(GcRef::Function(id.0));
        }
        self.functions.get_mut(id.0)
    }

    /// Mutable access to a freshly allocated (guaranteed white) closure before
    /// the next safepoint (`NEWCLOSURE`).
    #[inline]
    pub(crate) fn function_mut_unbarriered(&mut self, id: FnId) -> &mut Function {
        self.functions.get_mut(id.0)
    }

    #[inline]
    pub(crate) fn upval(&self, id: UpvalId) -> Upval {
        *self.upvals.get(id.0)
    }

    #[inline]
    pub(crate) fn upval_ref(&self, id: UpvalId) -> &Upval {
        self.upvals.get(id.0)
    }

    #[inline]
    pub(crate) fn set_upval(&mut self, id: UpvalId, upval: Upval) {
        if matches!(upval, Upval::Open(..))
            || matches!(upval, Upval::Closed(v) if v.is_collectable())
        {
            self.barrier(GcRef::Upval(id.0));
        }
        *self.upvals.get_mut(id.0) = upval;
    }

    /// While set, every allocation fails (the conformance harness's
    /// `setblockallocations`). Collection itself never allocates.
    pub(crate) fn set_blocked(&mut self, blocked: bool) {
        self.budget.set_blocked(blocked);
    }

    // ---- the collector -------------------------------------------------

    /// C++ `luaC_barrierback`: a store into a black object turns it gray
    /// again, to be traversed again before the cycle ends.
    /// One compare inline; the regray, needed only while a cycle runs, is
    /// out of line.
    #[inline(always)]
    fn barrier(&mut self, object: GcRef) {
        if self.gc.phase == Phase::Pause {
            return;
        }
        self.barrier_in_cycle(object);
    }

    #[inline(never)]
    fn barrier_in_cycle(&mut self, object: GcRef) {
        let was_black = match object {
            GcRef::Table(id) => self.tables.regray(id),
            GcRef::Function(id) => self.functions.regray(id),
            GcRef::Upval(id) => self.upvals.regray(id),
            GcRef::Proto(id) => self.protos.regray(id),
            GcRef::Thread(id) => self.threads.regray(id),
            GcRef::Userdata(id) => self.userdata.regray(id),
        };
        if was_black {
            self.gc.gray_again.push(object);
        }
    }

    /// The collector lists' storage, (address, capacity): the two gray
    /// lists in address order (they swap), then the weak list.
    #[cfg(test)]
    pub(crate) fn gc_list_storage(&self) -> Vec<(usize, usize)> {
        let storage = |v: &[GcRef], cap: usize| (v.as_ptr().addr(), cap);
        let mut lists = vec![
            storage(&self.gc.gray, self.gc.gray.capacity()),
            storage(&self.gc.gray_again, self.gc.gray_again.capacity()),
        ];
        lists.sort_unstable();
        lists.push((self.gc.weak.as_ptr().addr(), self.gc.weak.capacity()));
        lists
    }

    /// Whether the next step needs the root set (it starts or ends a cycle).
    pub(crate) fn step_needs_roots(&self) -> bool {
        matches!(self.gc.phase, Phase::Pause | Phase::Atomic)
    }

    /// C++ `gcstep`: one step of at most about `limit` work, from the
    /// phase the collector is in. `roots` is used (and needed) only when
    /// `step_needs_roots` says so. Returns the work done.
    pub(crate) fn gc_step(&mut self, limit: usize, roots: &[Value]) -> usize {
        match self.gc.phase {
            Phase::Pause => {
                for &root in roots {
                    self.mark_value(root);
                }
                self.gc.phase = Phase::Propagate;
                0
            }
            Phase::Propagate => {
                let work = self.propagate(limit);
                if self.gc.gray.is_empty() {
                    // A swap, not a take: both lists keep their storage, so
                    // a steady cycle allocates nothing (the audio thread
                    // steps the collector every block).
                    std::mem::swap(&mut self.gc.gray, &mut self.gc.gray_again);
                    self.gc.phase = Phase::PropagateAgain;
                }
                work
            }
            Phase::PropagateAgain => {
                let work = self.propagate(limit);
                if self.gc.gray.is_empty() {
                    self.gc.phase = Phase::Atomic;
                }
                work
            }
            Phase::Atomic => self.atomic(roots),
        }
    }

    /// Abandons a cycle in progress (C++ `luaC_fullgc` resetting the gray
    /// lists): every object white again, nothing queued.
    pub(crate) fn abandon_cycle(&mut self) {
        if self.gc.phase == Phase::Pause {
            return;
        }
        self.tables.whiten();
        self.functions.whiten();
        self.upvals.whiten();
        self.strings.whiten();
        self.protos.whiten();
        self.threads.whiten();
        self.buffers.whiten();
        self.userdata.whiten();
        self.gc.gray.clear();
        self.gc.gray_again.clear();
        self.gc.weak.clear();
        self.gc.phase = Phase::Pause;
    }

    /// Traverses gray objects until `limit` work is done or none is left.
    fn propagate(&mut self, limit: usize) -> usize {
        let mut work = 0usize;
        while work < limit {
            let Some(object) = self.gc.gray.pop() else {
                break;
            };
            work = work.saturating_add(self.traverse(object));
        }
        work
    }

    fn propagate_all(&mut self) -> usize {
        let mut work = 0usize;
        loop {
            work = work.saturating_add(self.propagate(usize::MAX));
            if self.gc.gray_again.is_empty() {
                return work;
            }
            std::mem::swap(&mut self.gc.gray, &mut self.gc.gray_again);
        }
    }

    /// C++ `atomic` plus the whole sweep: the roots again, everything
    /// gray, the weak tables cleared, every white object freed.
    fn atomic(&mut self, roots: &[Value]) -> usize {
        // The weak tables are traversed again (C++ moves `g->weak` to the
        // gray list): a table's mode may have changed since its traversal,
        // and one that is strong now must have its values marked.
        let mut weak = std::mem::take(&mut self.gc.weak);
        for &id in &weak {
            if self.tables.color(id) == Color::Black {
                self.tables.set_color(id, Color::Gray);
                self.gc.gray.push(GcRef::Table(id));
            }
        }
        weak.clear();
        self.gc.weak = weak;
        for &root in roots {
            self.mark_value(root);
        }
        self.remark_open_upvals();
        let mut work = self.propagate_all();
        work = work.saturating_add(self.clear_weak_tables());
        self.close_dead_upvals();
        let mut stats = CollectStats::default();
        let mut freed_bytes = 0usize;
        let pool_enabled = !self.budget.has_limit();
        let table_pools = &mut *self.table_pools;
        let (n, bytes) = self.tables.sweep(|_, table| {
            let cost = table_cost(table);
            if pool_enabled {
                let (mut array, nodes) = table.take_buffers();
                let nlen = nodes.len();
                if nlen.is_power_of_two()
                    && nlen <= MAX_POOLED_NODES
                    && let Some(pool) = table_pools.nodes.get_mut(nlen.trailing_zeros() as usize)
                    && pool.len() < pool.capacity()
                {
                    pool.push(nodes);
                }
                let acap = array.capacity();
                if (1..=MAX_POOLED_ARRAY).contains(&acap)
                    && let Some(pool) = table_pools.arrays.get_mut(acap.wrapping_sub(1))
                    && pool.len() < pool.capacity()
                {
                    array.clear();
                    pool.push(array);
                }
            }
            *table = Table::default();
            cost
        });
        stats.tables_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        let host_owned = &self.host_owned;
        let freed_natives = &mut self.freed_natives;
        let (n, bytes) = self.functions.sweep(|_, function| {
            if let Function::Native(native) = function
                && let Some((id, data)) = native.func.host()
                && host_owned.get(id.index()).copied().unwrap_or(false)
            {
                freed_natives.push((id, data));
            }
            let cost = function_cost(function);
            *function = Function::default();
            cost
        });
        stats.functions_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        let (n, bytes) = self.upvals.sweep(|_, upval| {
            *upval = Upval::default();
            UPVAL_BYTES
        });
        stats.upvalues_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        let dead_protos = &mut self.dead_protos;
        let (n, bytes) = self.protos.sweep(|index, cost| {
            dead_protos.push(index);
            std::mem::take(cost)
        });
        // Outside a frame loop (a host collection) the table is not shared
        // and the dead prototypes go now; otherwise at the next load.
        self.reap_protos();
        stats.protos_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        let mut stacks = 0usize;
        let pool_enabled = !self.budget.has_limit();
        let exec_pool = &mut self.exec_pool;
        let (n, bytes) = self.threads.sweep(|_, thread| {
            stacks = stacks.saturating_add(thread.stack_bytes());
            let exec = thread.reset();
            // Never grow `exec_pool` during GC sweep: only push into existing
            // reserved capacity so collection itself performs zero allocations.
            if pool_enabled
                && exec_pool.len() < exec_pool.capacity()
                && let Some(recycled) = prepare_exec_for_pool(exec)
            {
                exec_pool.push(recycled);
            }
            THREAD_BYTES
        });
        stats.threads_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        self.budget.credit_external(stacks);
        let interned = &mut self.interned;
        let (n, bytes) = self.strings.sweep(|index, string| {
            let cost = string_cost(string.bytes.len());
            interned.remove(string.intern_hash, index);
            *string = StrObj::default();
            cost
        });
        stats.strings_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        let (n, bytes) = self.buffers.sweep(|_, buffer| {
            let cost = buffer_cost(buffer.len());
            *buffer = Vec::new();
            cost
        });
        stats.buffers_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        // The payload is the host's: the sweep lists its key, and the host
        // drops it at its next drain point (userdata.rs).
        let freed_userdata = &mut self.freed_userdata;
        let (n, bytes) = self.userdata.sweep(|_, ud| {
            if ud.key != 0 {
                freed_userdata.push(ud.key);
            }
            let cost = userdata_cost(ud);
            *ud = Userdata::default();
            cost
        });
        stats.userdata_freed = n;
        freed_bytes = freed_bytes.saturating_add(bytes);
        self.budget.credit(freed_bytes);
        // The sweep's work, counted like the mark's (C++ counts swept
        // pages; here the bytes freed stand in for them).
        work = work.saturating_add(freed_bytes);
        self.gc.weak.clear();
        self.gc.phase = Phase::Pause;
        self.gc.cycles = self.gc.cycles.saturating_add(1);
        self.gc.live_after_cycle = self.budget.used();
        self.gc.last_stats = stats;
        work
    }

    /// C++ `remarkupvals`: marks the current value of every marked open
    /// upvalue. A closure can store through an open upvalue into a parked
    /// thread's stack after the upvalue was traversed, and an unreachable
    /// thread is not traversed again, so the new value is marked here.
    fn remark_open_upvals(&mut self) {
        let Heap {
            tables,
            functions,
            upvals,
            strings,
            protos,
            threads,
            buffers,
            userdata,
            gc,
            ..
        } = self;
        let mut marker = Marker {
            strings: &mut strings.colors,
            buffers: &mut buffers.colors,
            tables: &mut tables.colors,
            functions: &mut functions.colors,
            upvals: &mut upvals.colors,
            threads: &mut threads.colors,
            userdata: &mut userdata.colors,
            protos: &mut protos.colors,
            gray: &mut gc.gray,
        };
        for (idx, upval) in upvals.items.iter().enumerate() {
            let color = marker.upvals.get(idx).copied().unwrap_or(Color::Free);
            if matches!(color, Color::Gray | Color::Black)
                && let Upval::Open(thread, slot) = *upval
                && let Some(&v) = threads
                    .items
                    .get(thread.0 as usize)
                    .and_then(|t| t.exec.stack.get(slot as usize))
                && v.is_collectable()
            {
                marker.mark_value(v);
            }
        }
    }

    /// C++ `luaE_freethread` closing a dead thread's open upvalues: each
    /// one that is still reachable takes its slot's (marked) value.
    fn close_dead_upvals(&mut self) {
        let Heap {
            threads, upvals, ..
        } = self;
        for (thread, color) in threads.items.iter().zip(&threads.colors) {
            if *color != Color::White {
                continue;
            }
            for &(slot, id) in &thread.exec.open_upvals {
                if upvals.color(id.0) != Color::White {
                    let v = thread.exec.stack.get(slot).copied().unwrap_or_default();
                    *upvals.get_mut(id.0) = Upval::Closed(v);
                }
            }
        }
    }

    /// C++ `cleartable` over every weak table this cycle traversed: an
    /// entry goes when its key or value is an unmarked object. Strings are
    /// values, never cleared (C++ `isobjcleared` marks them instead). A
    /// table whose mode has `s` then shrinks its hash part (C++
    /// `tableresizeprotected`), which moves its nodes as C++ does.
    fn clear_weak_tables(&mut self) -> usize {
        let weak = std::mem::take(&mut self.gc.weak);
        let mut work = 0usize;
        for &id in &weak {
            let shrink = self.table_mode(self.tables.get(id).meta).contains(&b's');
            let Heap {
                tables,
                functions,
                upvals,
                strings,
                threads,
                buffers,
                userdata,
                budget,
                ..
            } = &mut *self;
            // Colors of other tables are read while this one is changed, so
            // the table is taken out of its slot for the pass.
            let mut table = std::mem::take(tables.get_mut(id));
            work = work.saturating_add(table_cost(&table));
            table.clear_entries(|v| match v {
                Value::String(s) => {
                    strings.mark(s.index, Color::Black);
                    false
                }
                Value::Table(t) => tables.color(t.0) == Color::White,
                Value::Function(f) => functions.color(f.0) == Color::White,
                Value::UpRef(u) => upvals.color(u.0) == Color::White,
                Value::Thread(t) => threads.color(t.0) == Color::White,
                Value::Buffer(b) => buffers.color(b.0) == Color::White,
                Value::Userdata(u) => userdata.color(u.0) == Color::White,
                Value::Nil
                | Value::Boolean(_)
                | Value::Number(_)
                | Value::Integer(_)
                | Value::Vector(_)
                | Value::LightUserdata(..) => false,
            });
            if shrink {
                table.shrink_hash(budget);
            }
            *tables.get_mut(id) = table;
        }
        self.gc.weak = weak;
        work
    }

    /// The `__mode` string of a table with metatable `meta`, up to its
    /// first zero byte (C++ `gettablemode`), or empty.
    fn table_mode(&self, meta: Option<TableId>) -> &[u8] {
        table_mode_in(&self.tables.items, &self.strings.items, self.mode_key, meta)
    }

    /// Marks `value`: a string black, any other object gray (queued).
    fn mark_value(&mut self, value: Value) {
        let Heap {
            tables,
            functions,
            upvals,
            strings,
            protos,
            threads,
            buffers,
            userdata,
            gc,
            ..
        } = self;
        let mut marker = Marker {
            strings: &mut strings.colors,
            buffers: &mut buffers.colors,
            tables: &mut tables.colors,
            functions: &mut functions.colors,
            upvals: &mut upvals.colors,
            threads: &mut threads.colors,
            userdata: &mut userdata.colors,
            protos: &mut protos.colors,
            gray: &mut gc.gray,
        };
        marker.mark_value(value);
    }

    /// Blackens one gray object, marking what it references directly via
    /// split arena borrows (C++ `propagatemark`). Returns the object's cost
    /// as the work done.
    fn traverse(&mut self, object: GcRef) -> usize {
        let Heap {
            tables,
            functions,
            upvals,
            strings,
            protos,
            proto_table,
            threads,
            buffers,
            userdata,
            gc,
            mode_key,
            ..
        } = self;
        let mut marker = Marker {
            strings: &mut strings.colors,
            buffers: &mut buffers.colors,
            tables: &mut tables.colors,
            functions: &mut functions.colors,
            upvals: &mut upvals.colors,
            threads: &mut threads.colors,
            userdata: &mut userdata.colors,
            protos: &mut protos.colors,
            gray: &mut gc.gray,
        };
        match object {
            GcRef::Table(id) => {
                let meta = tables.items.get(id as usize).and_then(|t| t.meta);
                let (weak_keys, weak_values) = if meta.is_some() {
                    let mode = table_mode_in(&tables.items, &strings.items, *mode_key, meta);
                    (mode.contains(&b'k'), mode.contains(&b'v'))
                } else {
                    (false, false)
                };
                let cost = if let Some(table) = tables.items.get_mut(id as usize) {
                    table.trace(weak_keys, weak_values, |v| marker.mark_value(v));
                    table_cost(table)
                } else {
                    TABLE_BYTES
                };
                if let Some(meta) = meta {
                    marker.mark_table(meta);
                }
                if weak_keys || weak_values {
                    gc.weak.push(id);
                }
                set_color(marker.tables, id, Color::Black);
                cost
            }
            GcRef::Function(id) => {
                let cost = if let Some(function) = functions.items.get(id as usize) {
                    match function {
                        Function::Lua(closure) => {
                            for &v in closure.upvals.as_slice() {
                                if v.is_collectable() {
                                    marker.mark_value(v);
                                }
                            }
                            marker.mark_table(closure.env);
                            marker.mark_proto(closure.proto_id);
                        }
                        Function::Native(native) => {
                            for &v in &native.upvals {
                                if v.is_collectable() {
                                    marker.mark_value(v);
                                }
                            }
                        }
                    }
                    function_cost(function)
                } else {
                    FUNCTION_BYTES
                };
                set_color(marker.functions, id, Color::Black);
                cost
            }
            GcRef::Upval(id) => {
                if let Some(&upval) = upvals.items.get(id as usize) {
                    match upval {
                        Upval::Closed(v) => {
                            if v.is_collectable() {
                                marker.mark_value(v);
                            }
                        }
                        // The value is a slot of that thread's stack. It is
                        // marked, not the thread (C++ `traverseclosure`): an
                        // unreachable thread dies, and `close_dead_upvals`
                        // closes its upvalues that are still reachable. A slot
                        // of the running thread is a root already.
                        Upval::Open(thread, slot) => {
                            if let Some(&v) = threads
                                .items
                                .get(thread.0 as usize)
                                .and_then(|t| t.exec.stack.get(slot as usize))
                                && v.is_collectable()
                            {
                                marker.mark_value(v);
                            }
                        }
                    }
                }
                set_color(marker.upvals, id, Color::Black);
                UPVAL_BYTES
            }
            GcRef::Thread(id) => {
                // Slots above the live top are dead: cleared, so an id
                // there cannot root a reused slot once the thread resumes
                // (as `gc_roots` does for the running thread).
                if let Some(thread) = threads.items.get_mut(id as usize) {
                    thread.clear_dead_slots();
                    thread.trace(|v| {
                        if v.is_collectable() {
                            marker.mark_value(v);
                        }
                    });
                }
                if gc.phase == Phase::Atomic {
                    set_color(marker.threads, id, Color::Black);
                } else {
                    // Stack stores are not barriered: traverse it again.
                    set_color(marker.threads, id, Color::Gray);
                    gc.gray_again.push(object);
                }
                THREAD_BYTES
            }
            GcRef::Userdata(id) => {
                let cost = if let Some(ud) = userdata.items.get(id as usize) {
                    if let Some(meta) = ud.meta {
                        marker.mark_table(meta);
                    }
                    userdata_cost(ud)
                } else {
                    USERDATA_BYTES
                };
                set_color(marker.userdata, id, Color::Black);
                cost
            }
            GcRef::Proto(id) => {
                let proto = proto_table.get(ProtoId(id));
                for &v in &proto.k {
                    if v.is_collectable() {
                        marker.mark_value(v);
                    }
                }
                if let Some(s) = proto.source() {
                    marker.mark_string(s);
                }
                if let Some(s) = proto.debugname() {
                    marker.mark_string(s);
                }
                for &child in proto.children() {
                    marker.mark_proto(child);
                }
                let cost = protos.items.get(id as usize).copied().unwrap_or(0);
                set_color(marker.protos, id, Color::Black);
                cost
            }
        }
    }

    /// The bytes the live objects and external buffers cost, recounted
    /// from the arenas. Equal to `Budget::used` unless something allocated
    /// around the budget (`Core::accounting_drift`).
    pub(crate) fn recount(&self) -> usize {
        let tables = self
            .tables
            .iter_live()
            .map(table_cost)
            .fold(0, usize::saturating_add);
        let strings = self
            .strings
            .iter_live()
            .map(|s| string_cost(s.bytes.len()))
            .fold(0, usize::saturating_add);
        let buffers = self
            .buffers
            .iter_live()
            .map(|b| buffer_cost(b.len()))
            .fold(0, usize::saturating_add);
        let userdata = self
            .userdata
            .iter_live()
            .map(userdata_cost)
            .fold(0, usize::saturating_add);
        let functions = self
            .functions
            .iter_live()
            .map(function_cost)
            .fold(0, usize::saturating_add);
        let protos = self
            .protos
            .iter_live()
            .copied()
            .fold(0, usize::saturating_add);
        tables
            .saturating_add(strings)
            .saturating_add(buffers)
            .saturating_add(userdata)
            .saturating_add(functions)
            .saturating_add(self.upvals.live().saturating_mul(UPVAL_BYTES))
            .saturating_add(protos)
            .saturating_add(self.threads.live().saturating_mul(THREAD_BYTES))
            .saturating_add(self.budget.external())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Heap, Phase, Proto, ProtoId};

    type TestResult = Result<(), &'static str>;

    fn collect(heap: &mut Heap) {
        heap.abandon_cycle();
        loop {
            heap.gc_step(usize::MAX, &[]);
            if heap.gc.phase == Phase::Pause {
                break;
            }
        }
    }

    fn proto(heap: &mut Heap, code: &[u32]) -> Result<ProtoId, &'static str> {
        let proto = Proto {
            code: Box::from(code),
            ..Proto::default()
        };
        heap.new_proto(proto).map_err(|_| "allocation failed")
    }

    #[test]
    fn a_collected_prototype_is_dropped_at_once_when_no_loop_holds_the_table() -> TestResult {
        let mut heap = Heap::new(None, 1 << 20);
        let id = proto(&mut heap, &[1, 2, 3])?;
        collect(&mut heap);
        if !heap.proto(id).code.is_empty() {
            return Err("the dead prototype is still in the table");
        }
        if heap.recount() != heap.total_bytes() {
            return Err("accounting drift");
        }
        Ok(())
    }

    #[test]
    fn a_held_table_keeps_a_dead_prototype_until_the_next_load_reaps_it() -> TestResult {
        let mut heap = Heap::new(None, 1 << 20);
        let before = heap.total_bytes();
        let dead = proto(&mut heap, &[1, 2, 3])?;
        // A frame loop holds the table across the collection.
        let held = Arc::clone(heap.proto_table());
        collect(&mut heap);
        if heap.total_bytes() != before {
            return Err("the sweep did not credit the prototype");
        }
        if heap.proto(dead).code.len() != 3 {
            return Err("a held table changed");
        }
        // The next load reaps the dead slot before reusing its id; the
        // loop's table is untouched.
        let new = proto(&mut heap, &[9])?;
        if new != dead {
            return Err("the freed id was not reused");
        }
        if heap.proto(new).code.first() != Some(&9) {
            return Err("the new prototype is not in its slot");
        }
        if held.get(dead).code.len() != 3 {
            return Err("the held table changed under the loop");
        }
        drop(held);
        if heap.recount() != heap.total_bytes() {
            return Err("accounting drift");
        }
        Ok(())
    }

    #[test]
    fn intern_table_handles_insert_delete_wraparound_and_sweep() -> TestResult {
        let mut heap = Heap::new_with_seed(None, 1 << 20, Some((0x1111, 0x2222)));
        let mut ids = Vec::new();
        for i in 0..512u32 {
            let s = format!("key_{i}");
            let id = heap.intern(s.as_bytes()).map_err(|_| "intern")?;
            ids.push((s, id));
        }
        for (s, id) in &ids {
            let again = heap.intern(s.as_bytes()).map_err(|_| "re-intern")?;
            if again != *id {
                return Err("intern id mismatch");
            }
        }
        // Keep only every 3rd string live across a full GC sweep, exercising
        // backward-shift deletion across wraparound boundaries.
        let roots: Vec<_> = ids
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 3 == 0)
            .map(|(_, (_, id))| crate::value::Value::String(*id))
            .collect();
        heap.abandon_cycle();
        loop {
            heap.gc_step(usize::MAX, &roots);
            if heap.gc.phase == Phase::Pause {
                break;
            }
        }
        for (i, (s, id)) in ids.iter().enumerate() {
            if i % 3 == 0 {
                let found = heap.intern(s.as_bytes()).map_err(|_| "kept intern")?;
                if found != *id {
                    return Err("kept string lost after backward-shift delete");
                }
            }
        }
        if heap.recount() != heap.total_bytes() {
            return Err("accounting drift after intern sweep");
        }
        Ok(())
    }

    #[test]
    fn default_intern_seeds_are_distinct_across_heaps() {
        let a = Heap::new(None, 1 << 20);
        let b = Heap::new(None, 1 << 20);
        assert_ne!(
            (a.interned.k0, a.interned.k1),
            (b.interned.k0, b.interned.k1)
        );
    }

    #[test]
    fn copy_table_array_slice_barriers_cross_table_gc_refs() -> TestResult {
        let mut heap = Heap::new(None, 1 << 20);
        let dst = heap.new_table(4, 0).map_err(|_| "dst")?;
        let src = heap.new_table(4, 0).map_err(|_| "src")?;
        heap.table_fill_array(dst, crate::value::Value::Number(1.0));
        // Start an incremental cycle and blacken `dst`.
        let roots = [
            crate::value::Value::Table(dst),
            crate::value::Value::Table(src),
        ];
        heap.gc_step(usize::MAX, &roots); // Pause -> Propagate
        heap.gc_step(usize::MAX, &roots); // Propagate -> PropagateAgain (`dst` is Black)
        let s = heap.intern(b"barriered-via-copy").map_err(|_| "intern")?;
        assert!(heap.table_set_array_slot(src, 0, crate::value::Value::String(s)));
        assert!(heap.copy_table_array_slice(src, 0, dst, 0, 1));
        // Drop `src` from roots so `s` is reachable ONLY through `dst`.
        let roots_only_dst = [crate::value::Value::Table(dst)];
        loop {
            heap.gc_step(usize::MAX, &roots_only_dst);
            if heap.gc.phase == Phase::Pause {
                break;
            }
        }
        assert_eq!(heap.str_bytes(s), b"barriered-via-copy");
        Ok(())
    }

    #[test]
    fn streaming_intern_hash_matches_one_shot_across_chunk_sizes() {
        let (k0, k1) = (0x1234_5678_9abc_def0, 0xfedc_ba98_7654_3211);
        let data: Vec<u8> = (0..5000usize)
            .map(|i| (i.wrapping_mul(31).wrapping_add(17)) as u8)
            .collect();
        for len in (0..=128).chain([255, 256, 2048, 2049, 4096, 4097, 5000]) {
            let slice = data.get(..len).unwrap_or(&[]);
            let expected = super::intern_hash_bytes(slice, k0, k1);
            for chunk_size in [1usize, 3, 7, 16, 31, 32, 33, 64, 4096] {
                let mut hasher = super::InternHasher::new(k0, k1);
                for chunk in slice.chunks(chunk_size) {
                    hasher.update(chunk);
                }
                assert_eq!(
                    hasher.finish(),
                    expected,
                    "len={len} chunk_size={chunk_size}"
                );
            }
        }
    }

    #[test]
    fn find_interned_rep_handles_tiled_and_over_2048_patterns() -> TestResult {
        let mut heap = Heap::new(None, 1 << 20);
        for &(pat_len, reps) in &[
            (1usize, 5000usize),
            (7, 700),
            (2048, 3),
            (2049, 3),
            (3000, 2),
        ] {
            let pat: Vec<u8> = (0..pat_len)
                .map(|i| b'a'.wrapping_add((i % 26) as u8))
                .collect();
            let full: Vec<u8> = pat.repeat(reps);
            let pat_id = heap.intern(&pat).map_err(|_| "intern pat")?;
            let full_id = heap.intern(&full).map_err(|_| "intern full")?;
            let found = heap.find_interned_rep(pat_id, reps, full.len());
            assert_eq!(found, Ok(full_id), "pat_len={pat_len} reps={reps}");
        }
        assert_eq!(heap.recount(), heap.total_bytes());
        Ok(())
    }
}
