//! renderer/include/rive/renderer/trivial_block_allocator.hpp; reusable bump-slab arena allocators.

const DEFAULT_SLAB_BYTES: usize = 64 * 1024;
const MAX_INITIAL_SLAB_BYTES: usize = 512 * 1024;
const MAX_GROWTH_SLAB_BYTES: usize = 512 * 1024;
const MAX_RETAINED_BYTES: usize = 4 * 1024 * 1024;
const SLAB_MIN_ALIGN: usize = 16;

const LINKED_LIST_CHUNK_LEN: usize = 64;
const LINKED_LIST_MAX_RETAINED_CHUNKS: usize = 64;

static NEXT_ALLOCATOR_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct Slab {
    ptr: core::ptr::NonNull<u8>,
    layout: core::alloc::Layout,
    offset: usize,
}

impl Slab {
    fn new(size: usize, align: usize) -> Self {
        let align = align.max(SLAB_MIN_ALIGN);
        let size = size.max(1);
        let layout =
            core::alloc::Layout::from_size_align(size, align).expect("arena slab layout");
        let raw = unsafe { std::alloc::alloc(layout) };
        let Some(ptr) = core::ptr::NonNull::new(raw) else {
            std::alloc::handle_alloc_error(layout);
        };
        Self {
            ptr,
            layout,
            offset: 0,
        }
    }

    #[inline(always)]
    fn try_alloc(&mut self, size: usize, align: usize) -> Option<*mut u8> {
        let base = self.ptr.as_ptr() as usize;
        let current = base.checked_add(self.offset)?;
        let align_mask = align - 1;
        let aligned = current.checked_add(align_mask)? & !align_mask;
        let pad = aligned - current;
        let start = self.offset.checked_add(pad)?;
        let end = start.checked_add(size)?;
        if end > self.layout.size() {
            return None;
        }
        self.offset = end;
        Some(unsafe { self.ptr.as_ptr().add(start) })
    }
}

impl Drop for Slab {
    fn drop(&mut self) {
        unsafe { std::alloc::dealloc(self.ptr.as_ptr(), self.layout) };
    }
}

pub(crate) struct ExternalArenaAlloc<T> {
    pub(crate) ptr: *mut T,
    pub(crate) drop_fn: unsafe fn(*mut u8),
    #[cfg(debug_assertions)]
    pub(crate) live_counter: std::rc::Rc<std::cell::Cell<usize>>,
}

#[derive(Clone, Copy)]
pub(crate) struct ArenaMark {
    allocator_id: u64,
    generation: u64,
    slab_idx: usize,
    slab_offset: usize,
    allocation_count: usize,
    non_external_allocs: usize,
    drops_len: usize,
    #[cfg(debug_assertions)]
    live_external_owners: usize,
}

/// Reusable bump-pointer slab arena.
///
/// Slabs are allocated lazily and retained across `reset()` up to
/// `MAX_RETAINED_BYTES` so steady-state frames perform zero heap allocations or
/// deallocations for per-frame draws and clip matrices.
pub struct TrivialBlockAllocator {
    allocator_id: u64,
    generation: u64,
    slabs: Vec<Slab>,
    current_slab: usize,
    initial_slab_bytes: usize,
    drops: Vec<(*mut u8, unsafe fn(*mut u8))>,
    allocation_count: usize,
    non_external_allocs: usize,
    #[cfg(debug_assertions)]
    live_external_owners: std::rc::Rc<std::cell::Cell<usize>>,
}

impl Default for TrivialBlockAllocator {
    fn default() -> Self {
        Self::with_capacity_in_bytes(DEFAULT_SLAB_BYTES)
    }
}

impl TrivialBlockAllocator {
    pub fn with_capacity_in_bytes(bytes: usize) -> Self {
        let initial_slab_bytes = if bytes == 0 {
            DEFAULT_SLAB_BYTES
        } else {
            bytes.clamp(DEFAULT_SLAB_BYTES, MAX_INITIAL_SLAB_BYTES)
        };
        let allocator_id = NEXT_ALLOCATOR_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            allocator_id,
            generation: 0,
            slabs: Vec::new(),
            current_slab: 0,
            initial_slab_bytes,
            drops: Vec::new(),
            allocation_count: 0,
            non_external_allocs: 0,
            #[cfg(debug_assertions)]
            live_external_owners: std::rc::Rc::new(std::cell::Cell::new(0)),
        }
    }

    #[inline]
    fn alloc_raw(&mut self, layout: core::alloc::Layout) -> *mut u8 {
        if layout.size() == 0 {
            return layout.align() as *mut u8;
        }
        if let Some(slab) = self.slabs.get_mut(self.current_slab) {
            if let Some(ptr) = slab.try_alloc(layout.size(), layout.align()) {
                return ptr;
            }
        }
        self.alloc_raw_slow(layout)
    }

    #[cold]
    fn alloc_raw_slow(&mut self, layout: core::alloc::Layout) -> *mut u8 {
        let start_next = if self.slabs.is_empty() {
            0
        } else {
            self.current_slab + 1
        };
        for idx in start_next..self.slabs.len() {
            if let Some(ptr) = self.slabs[idx].try_alloc(layout.size(), layout.align()) {
                self.current_slab = idx;
                return ptr;
            }
        }
        let prev_size = self
            .slabs
            .last()
            .map_or(0, |slab| slab.layout.size().saturating_mul(2).min(MAX_GROWTH_SLAB_BYTES));
        let slab_size = layout
            .size()
            .max(self.initial_slab_bytes)
            .max(prev_size);
        let mut slab = Slab::new(slab_size, layout.align());
        let ptr = slab
            .try_alloc(layout.size(), layout.align())
            .expect("freshly allocated slab fits requested layout");
        self.slabs.push(slab);
        self.current_slab = self.slabs.len() - 1;
        ptr
    }

    #[inline]
    pub fn make<T>(&mut self, value: T) -> *mut T {
        unsafe fn drop_value<T>(ptr: *mut u8) {
            unsafe { core::ptr::drop_in_place(ptr.cast::<T>()) };
        }

        let ptr = self.alloc_raw(core::alloc::Layout::new::<T>()).cast::<T>();
        unsafe { ptr.write(value) };
        if core::mem::needs_drop::<T>() {
            self.drops.push((ptr.cast(), drop_value::<T>));
        }
        self.allocation_count += 1;
        self.non_external_allocs += 1;
        ptr
    }

    /// Allocates `value` inside the arena while delegating `drop_in_place` to
    /// an external owner (`DrawUniquePtr`) that is guaranteed to drop before
    /// `reset()`.
    #[inline]
    pub(crate) fn make_external<T>(&mut self, value: T) -> ExternalArenaAlloc<T> {
        unsafe fn drop_value<T>(ptr: *mut u8) {
            unsafe { core::ptr::drop_in_place(ptr.cast::<T>()) };
        }

        let ptr = self.alloc_raw(core::alloc::Layout::new::<T>()).cast::<T>();
        unsafe { ptr.write(value) };
        self.allocation_count += 1;
        #[cfg(debug_assertions)]
        self.live_external_owners
            .set(self.live_external_owners.get() + 1);
        ExternalArenaAlloc {
            ptr,
            drop_fn: drop_value::<T>,
            #[cfg(debug_assertions)]
            live_counter: std::rc::Rc::clone(&self.live_external_owners),
        }
    }

    pub unsafe fn makePODArray<T>(&mut self, count: usize) -> *mut T {
        if count == 0 {
            return core::ptr::null_mut();
        }
        let layout = core::alloc::Layout::array::<T>(count).expect("arena POD array layout");
        let ptr = self.alloc_raw(layout);
        if layout.size() != 0 {
            unsafe { core::ptr::write_bytes(ptr, 0, layout.size()) };
        }
        self.allocation_count += 1;
        self.non_external_allocs += 1;
        ptr.cast::<T>()
    }

    pub fn reset(&mut self) {
        self.reset_inner(false);
    }

    fn reset_inner(&mut self, release_all_slabs: bool) {
        #[cfg(debug_assertions)]
        debug_assert_eq!(
            self.live_external_owners.get(),
            0,
            "TrivialBlockAllocator::reset called while an arena-owned DrawUniquePtr is still alive"
        );
        self.generation = self.generation.wrapping_add(1);
        self.allocation_count = 0;
        self.non_external_allocs = 0;
        self.current_slab = 0;

        // Guard ensures remaining stored destructors run and slab offsets/storage
        // are cleaned up even if one destructor panics during unwind.
        struct ResetGuard<'a> {
            drops: &'a mut Vec<(*mut u8, unsafe fn(*mut u8))>,
            slabs: &'a mut Vec<Slab>,
            release_all_slabs: bool,
        }
        impl Drop for ResetGuard<'_> {
            fn drop(&mut self) {
                while let Some((ptr, drop_value)) = self.drops.pop() {
                    unsafe { drop_value(ptr) };
                }
                if self.release_all_slabs {
                    self.slabs.clear();
                } else {
                    let mut retained_bytes = 0usize;
                    let mut keep = 0usize;
                    for slab in self.slabs.iter_mut() {
                        slab.offset = 0;
                        if retained_bytes.saturating_add(slab.layout.size()) <= MAX_RETAINED_BYTES {
                            retained_bytes = retained_bytes.saturating_add(slab.layout.size());
                            keep += 1;
                        } else {
                            break;
                        }
                    }
                    self.slabs.truncate(keep);
                }
            }
        }
        let guard = ResetGuard {
            drops: &mut self.drops,
            slabs: &mut self.slabs,
            release_all_slabs,
        };
        while let Some((ptr, drop_value)) = guard.drops.pop() {
            unsafe { drop_value(ptr) };
        }
        drop(guard);
    }

    pub fn empty(&self) -> bool {
        self.allocation_count == 0
    }

    /// Captures the current bump cursor so a rejected speculative allocation
    /// (whose external `DrawUniquePtr` owners have already been dropped) can
    /// reclaim its slab space immediately.
    #[inline]
    pub(crate) fn mark(&self) -> ArenaMark {
        let slab_offset = self
            .slabs
            .get(self.current_slab)
            .map_or(0, |slab| slab.offset);
        ArenaMark {
            allocator_id: self.allocator_id,
            generation: self.generation,
            slab_idx: self.current_slab,
            slab_offset,
            allocation_count: self.allocation_count,
            non_external_allocs: self.non_external_allocs,
            drops_len: self.drops.len(),
            #[cfg(debug_assertions)]
            live_external_owners: self.live_external_owners.get(),
        }
    }

    /// Rewinds the bump cursor back to `mark` after all external owners created
    /// since `mark` have dropped. No-ops safely if the mark belongs to another
    /// allocator, predates a `reset()`, precedes a non-external (`make` or
    /// `makePODArray`) allocation, or lies ahead of the current cursor.
    #[inline]
    pub(crate) fn rewind_to(&mut self, mark: ArenaMark) {
        if self.allocator_id != mark.allocator_id
            || self.generation != mark.generation
            || self.non_external_allocs != mark.non_external_allocs
            || self.drops.len() != mark.drops_len
            || self.allocation_count < mark.allocation_count
            || self.current_slab < mark.slab_idx
        {
            return;
        }
        if let Some(slab) = self.slabs.get(mark.slab_idx) {
            if self.current_slab == mark.slab_idx && slab.offset < mark.slab_offset {
                return;
            }
        } else if mark.slab_offset != 0 {
            return;
        }
        #[cfg(debug_assertions)]
        debug_assert_eq!(
            self.live_external_owners.get(),
            mark.live_external_owners,
            "TrivialBlockAllocator::rewind_to called while post-mark DrawUniquePtr is still alive"
        );
        if mark.slab_idx < self.slabs.len() {
            for slab in &mut self.slabs[mark.slab_idx + 1..] {
                slab.offset = 0;
            }
            self.slabs[mark.slab_idx].offset = mark.slab_offset;
        }
        self.current_slab = mark.slab_idx;
        self.allocation_count = mark.allocation_count;
    }

    /// Resets live allocations and releases every retained slab back to the
    /// allocator (used by `RenderContext::releaseResources`).
    pub fn release_storage(&mut self) {
        self.reset_inner(true);
        self.slabs.shrink_to_fit();
        self.drops.shrink_to_fit();
    }

    #[cfg(any(test, feature = "with-rive-tools"))]
    pub(crate) fn retained_slab_count(&self) -> usize {
        self.slabs.len()
    }
}

impl Drop for TrivialBlockAllocator {
    fn drop(&mut self) {
        self.release_storage();
    }
}

pub struct TrivialArrayAllocator<T: bytemuck::Pod, const ALIGN: usize = 1> {
    slabs: Vec<Slab>,
    current_slab: usize,
    initial_slab_bytes: usize,
    last_ptr: *mut T,
    last_count: usize,
    last_slab: usize,
}

impl<T: bytemuck::Pod, const ALIGN: usize> TrivialArrayAllocator<T, ALIGN> {
    pub fn with_capacity(capacity: usize) -> Self {
        let elem_bytes = core::mem::size_of::<T>().saturating_mul(capacity);
        let initial_slab_bytes = elem_bytes.clamp(DEFAULT_SLAB_BYTES, MAX_INITIAL_SLAB_BYTES);
        Self {
            slabs: Vec::new(),
            current_slab: 0,
            initial_slab_bytes,
            last_ptr: core::ptr::null_mut(),
            last_count: 0,
            last_slab: 0,
        }
    }

    pub fn alloc(&mut self, count: usize) -> *mut T {
        if count == 0 {
            return core::ptr::null_mut();
        }
        let align = ALIGN.max(core::mem::align_of::<T>());
        assert!(align.is_power_of_two());
        let size = core::mem::size_of::<T>()
            .checked_mul(count)
            .expect("trivial array size");
        if size == 0 {
            let ptr = align as *mut T;
            self.last_ptr = ptr;
            self.last_count = count;
            self.last_slab = self.current_slab;
            return ptr;
        }
        let raw = if let Some(slab) = self.slabs.get_mut(self.current_slab) {
            if let Some(ptr) = slab.try_alloc(size, align) {
                ptr
            } else {
                self.alloc_slow(size, align)
            }
        } else {
            self.alloc_slow(size, align)
        };
        unsafe { core::ptr::write_bytes(raw, 0, size) };
        let ptr = raw.cast::<T>();
        debug_assert_eq!((ptr as usize) & (align - 1), 0);
        self.last_ptr = ptr;
        self.last_count = count;
        self.last_slab = self.current_slab;
        ptr
    }

    #[cold]
    fn alloc_slow(&mut self, size: usize, align: usize) -> *mut u8 {
        let start_next = if self.slabs.is_empty() {
            0
        } else {
            self.current_slab + 1
        };
        for idx in start_next..self.slabs.len() {
            if let Some(ptr) = self.slabs[idx].try_alloc(size, align) {
                self.current_slab = idx;
                return ptr;
            }
        }
        let prev_size = self
            .slabs
            .last()
            .map_or(0, |slab| slab.layout.size().saturating_mul(2).min(MAX_GROWTH_SLAB_BYTES));
        let slab_size = size.max(self.initial_slab_bytes).max(prev_size);
        let mut slab = Slab::new(slab_size, align);
        let ptr = slab
            .try_alloc(size, align)
            .expect("freshly allocated array slab fits requested size");
        self.slabs.push(slab);
        self.current_slab = self.slabs.len() - 1;
        ptr
    }

    pub fn rewindLastAllocation(&mut self, rewind_count: usize) {
        assert!(!self.last_ptr.is_null(), "rewind requires an allocation");
        assert!(rewind_count <= self.last_count);
        self.last_count -= rewind_count;
        let rewind_bytes = rewind_count * core::mem::size_of::<T>();
        if rewind_bytes != 0 {
            if let Some(slab) = self.slabs.get_mut(self.last_slab) {
                debug_assert!(slab.offset >= rewind_bytes);
                slab.offset -= rewind_bytes;
            }
        }
    }

    pub fn reset(&mut self) {
        self.last_ptr = core::ptr::null_mut();
        self.last_count = 0;
        self.last_slab = 0;
        self.current_slab = 0;
        let mut retained_bytes = 0usize;
        let mut keep = 0usize;
        for slab in &mut self.slabs {
            slab.offset = 0;
            if retained_bytes.saturating_add(slab.layout.size()) <= MAX_RETAINED_BYTES {
                retained_bytes = retained_bytes.saturating_add(slab.layout.size());
                keep += 1;
            } else {
                break;
            }
        }
        self.slabs.truncate(keep);
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        if self.last_ptr.is_null() || self.last_count == 0 {
            &mut []
        } else {
            unsafe { core::slice::from_raw_parts_mut(self.last_ptr, self.last_count) }
        }
    }

    /// Resets live array allocations and releases every retained slab back to
    /// the allocator (used by `RenderContext::releaseResources`).
    pub fn release_storage(&mut self) {
        self.reset();
        self.slabs.clear();
        self.slabs.shrink_to_fit();
    }
}

impl<T: bytemuck::Pod, const ALIGN: usize> Default for TrivialArrayAllocator<T, ALIGN> {
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

/// RAII backing storage for one fixed-capacity chunk of `BlockAllocatedLinkedList`.
///
/// Storing chunks inside an owned RAII wrapper guarantees chunk memory is
/// deallocated even if a node destructor panics while `BlockAllocatedLinkedList`
/// is dropping.
struct LinkedListChunk<T> {
    ptr: core::ptr::NonNull<T>,
}

impl<T> LinkedListChunk<T> {
    fn layout() -> core::alloc::Layout {
        core::alloc::Layout::array::<T>(LINKED_LIST_CHUNK_LEN).expect("linked list chunk layout")
    }

    fn alloc() -> Self {
        let layout = Self::layout();
        if layout.size() == 0 {
            return Self {
                ptr: core::ptr::NonNull::dangling(),
            };
        }
        let raw = unsafe { std::alloc::alloc(layout) }.cast::<T>();
        match core::ptr::NonNull::new(raw) {
            Some(ptr) => Self { ptr },
            None => std::alloc::handle_alloc_error(layout),
        }
    }

    #[inline(always)]
    fn as_ptr(&self) -> *mut T {
        self.ptr.as_ptr()
    }
}

impl<T> Drop for LinkedListChunk<T> {
    fn drop(&mut self) {
        let layout = Self::layout();
        if layout.size() != 0 {
            unsafe { std::alloc::dealloc(self.ptr.as_ptr().cast(), layout) };
        }
    }
}

/// Chunked reusable slab pool for intrusive linked lists (e.g. `DrawBatch`).
///
/// Uses raw chunk pointers (`NonNull<T>` inside RAII `LinkedListChunk<T>`) so
/// pushing a new element never forms a mutable slice overlapping already-live
/// nodes in the same chunk, and unwinding during drop never leaks chunks.
pub struct BlockAllocatedLinkedList<T> {
    chunks: Vec<LinkedListChunk<T>>,
    len: usize,
    tail: *mut T,
}

impl<T> Default for BlockAllocatedLinkedList<T> {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
            tail: core::ptr::null_mut(),
        }
    }
}

impl<T> BlockAllocatedLinkedList<T> {
    #[inline]
    fn head_ptr(&self) -> *const T {
        if self.len == 0 {
            core::ptr::null()
        } else {
            self.chunks[0].as_ptr() as *const T
        }
    }

    fn drop_live_nodes(&mut self) {
        let count = self.len;
        // Clear live range before invoking any destructor so a panicking drop
        // never causes `Drop for BlockAllocatedLinkedList` to double-drop.
        self.len = 0;
        self.tail = core::ptr::null_mut();
        if core::mem::needs_drop::<T>() && count != 0 {
            struct RemainingDropGuard<'a, T> {
                chunks: &'a [LinkedListChunk<T>],
                next: usize,
                end: usize,
            }
            impl<T> Drop for RemainingDropGuard<'_, T> {
                fn drop(&mut self) {
                    while self.next < self.end {
                        let index = self.next;
                        self.next += 1;
                        let chunk_idx = index / LINKED_LIST_CHUNK_LEN;
                        let slot = index % LINKED_LIST_CHUNK_LEN;
                        unsafe {
                            core::ptr::drop_in_place(self.chunks[chunk_idx].as_ptr().add(slot));
                        }
                    }
                }
            }
            let mut guard = RemainingDropGuard {
                chunks: &self.chunks,
                next: 0,
                end: count,
            };
            while guard.next < guard.end {
                let index = guard.next;
                guard.next += 1;
                let chunk_idx = index / LINKED_LIST_CHUNK_LEN;
                let slot = index % LINKED_LIST_CHUNK_LEN;
                unsafe {
                    core::ptr::drop_in_place(guard.chunks[chunk_idx].as_ptr().add(slot));
                }
            }
        }
    }

    /// Drops all live nodes and releases every retained chunk back to the
    /// allocator (used by `RenderContext::releaseResources`).
    pub fn release_storage(&mut self) {
        self.drop_live_nodes();
        self.chunks.clear();
        self.chunks.shrink_to_fit();
    }

    #[cfg(any(test, feature = "with-rive-tools"))]
    pub(crate) fn retained_chunk_count(&self) -> usize {
        self.chunks.len()
    }
}

impl<T: super::next_ptr_range_hpp::NextPtrNodeMut> BlockAllocatedLinkedList<T> {
    pub fn push_back(&mut self, value: T) -> *mut T {
        let chunk_idx = self.len / LINKED_LIST_CHUNK_LEN;
        let slot = self.len % LINKED_LIST_CHUNK_LEN;
        if chunk_idx == self.chunks.len() {
            self.chunks.push(LinkedListChunk::alloc());
        }
        struct PendingNodeGuard<T> {
            ptr: *mut T,
            committed: bool,
        }
        impl<T> Drop for PendingNodeGuard<T> {
            fn drop(&mut self) {
                if !self.committed {
                    unsafe { core::ptr::drop_in_place(self.ptr) };
                }
            }
        }
        let ptr = unsafe { self.chunks[chunk_idx].as_ptr().add(slot) };
        unsafe { ptr.write(value) };
        let mut guard = PendingNodeGuard {
            ptr,
            committed: false,
        };
        if !self.tail.is_null() {
            unsafe {
                (&mut *self.tail).set_next_ptr(Some(core::ptr::NonNull::new_unchecked(ptr)));
            }
        }
        guard.committed = true;
        self.tail = ptr;
        self.len += 1;
        ptr
    }

    pub fn clear(&mut self) {
        self.drop_live_nodes();
        self.chunks
            .truncate(self.chunks.len().min(LINKED_LIST_MAX_RETAINED_CHUNKS));
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn tail(&mut self) -> *mut T {
        self.tail
    }

    /// # Safety
    /// Nodes reachable through NextPtrNode must be valid and immutable for the
    /// returned borrow. The next chain must terminate at null.
    pub unsafe fn begin(&self) -> super::next_ptr_range_hpp::NextPtrIterator<'_, T> {
        unsafe { super::next_ptr_range_hpp::NextPtrIterator::new(self.head_ptr()) }
    }

    pub fn end(&self) -> super::next_ptr_range_hpp::NextPtrIterator<'_, T> {
        unsafe { super::next_ptr_range_hpp::NextPtrIterator::new(core::ptr::null()) }
    }

    /// # Safety
    /// Nodes reachable through NextPtrNode must be valid and immutable for the
    /// returned borrow. The next chain must terminate at null.
    pub unsafe fn iter(&self) -> impl Iterator<Item = &T> {
        unsafe { super::next_ptr_range_hpp::NextPtrRange::new(self.head_ptr(), core::ptr::null()) }
            .into_iter()
    }
}

impl<T> Drop for BlockAllocatedLinkedList<T> {
    fn drop(&mut self) {
        // `self.chunks` (`Vec<LinkedListChunk<T>>`) drops automatically after
        // `drop_live_nodes()` returns OR unwinds, so chunk storage never leaks.
        self.drop_live_nodes();
    }
}

#[cfg(any(test, feature = "with-rive-tools"))]
pub(crate) fn verify_allocator_invariants() {
    use super::next_ptr_range_hpp::{NextPtrNode, NextPtrNodeMut};
    use std::cell::RefCell;
    use std::rc::Rc;

    // 1. TrivialBlockAllocator slab rollover, pointer stability, LIFO drop order, reuse, and trim.
    {
        let drop_log = Rc::new(RefCell::new(Vec::<u32>::new()));
        struct LoggedDrop {
            id: u32,
            _pad: [u8; 4096],
            log: Rc<RefCell<Vec<u32>>>,
        }
        impl Drop for LoggedDrop {
            fn drop(&mut self) {
                self.log.borrow_mut().push(self.id);
            }
        }

        let mut arena = TrivialBlockAllocator::with_capacity_in_bytes(DEFAULT_SLAB_BYTES);
        assert!(arena.empty());
        let mut ptrs = Vec::new();
        // 32 * >4 KiB > 128 KiB -> forces rollover beyond the 64 KiB initial slab.
        for id in 0..32u32 {
            let p = arena.make(LoggedDrop {
                id,
                _pad: [id as u8; 4096],
                log: Rc::clone(&drop_log),
            });
            ptrs.push(p);
        }
        assert!(!arena.empty());
        let slabs_after_frame1 = arena.retained_slab_count();
        assert!(
            slabs_after_frame1 >= 2,
            "expected multi-slab rollover, got {slabs_after_frame1}"
        );
        // Earlier pointers must remain valid after later slabs were allocated.
        for (idx, &p) in ptrs.iter().enumerate() {
            assert_eq!(unsafe { (*p).id }, idx as u32);
        }
        let first_slab_addr = arena.slabs[0].ptr.as_ptr() as usize;
        let second_slab_addr = arena.slabs[1].ptr.as_ptr() as usize;

        arena.reset();
        assert!(arena.empty());
        assert_eq!(
            *drop_log.borrow(),
            (0..32u32).rev().collect::<Vec<_>>(),
            "drops must execute in LIFO order"
        );
        assert_eq!(arena.retained_slab_count(), slabs_after_frame1);

        // Second frame with identical workload reuses the retained slabs without allocating new ones.
        drop_log.borrow_mut().clear();
        for id in 0..32u32 {
            arena.make(LoggedDrop {
                id,
                _pad: [0; 4096],
                log: Rc::clone(&drop_log),
            });
        }
        assert_eq!(arena.retained_slab_count(), slabs_after_frame1);
        assert_eq!(arena.slabs[0].ptr.as_ptr() as usize, first_slab_addr);
        assert_eq!(arena.slabs[1].ptr.as_ptr() as usize, second_slab_addr);
        arena.reset();

        // Oversized > MAX_RETAINED_BYTES slab must be released on reset rather than retained forever.
        let _big = unsafe { arena.makePODArray::<u8>(MAX_RETAINED_BYTES + 4096) };
        arena.reset();
        let total_retained: usize = arena.slabs.iter().map(|s| s.layout.size()).sum();
        assert!(
            total_retained <= MAX_RETAINED_BYTES,
            "retained slab bytes {total_retained} exceeded cap {MAX_RETAINED_BYTES}"
        );
    }

    // 2. TrivialArrayAllocator alignment, rewindLastAllocation, rollover, and reuse.
    {
        let mut arrays = TrivialArrayAllocator::<u32, 16>::with_capacity(64);
        let p0 = arrays.alloc(20_000); // 80 KiB > 64 KiB initial slab
        assert_eq!((p0 as usize) & 15, 0);
        arrays.as_mut_slice().fill(7);
        arrays.rewindLastAllocation(5_000);
        assert_eq!(arrays.as_mut_slice().len(), 15_000);
        let p1 = arrays.alloc(20_000); // rolls over to slab 2
        assert_eq!((p1 as usize) & 15, 0);
        assert!(arrays.slabs.len() >= 2);
        let slabs_before = arrays.slabs.len();
        arrays.reset();
        assert_eq!(arrays.as_mut_slice().len(), 0);
        let _p2 = arrays.alloc(15_000);
        let _p3 = arrays.alloc(20_000);
        assert_eq!(arrays.slabs.len(), slabs_before);
    }

    // 3. BlockAllocatedLinkedList multi-chunk rollover, reuse, and unwind-safe drop.
    {
        struct TrackedNode {
            id: usize,
            next: Option<core::ptr::NonNull<TrackedNode>>,
            panic_on_drop: bool,
            counts: Rc<RefCell<Vec<usize>>>,
        }
        impl NextPtrNode for TrackedNode {
            fn next_ptr(&self) -> Option<core::ptr::NonNull<Self>> {
                self.next
            }
        }
        impl NextPtrNodeMut for TrackedNode {
            fn set_next_ptr(&mut self, next: Option<core::ptr::NonNull<Self>>) {
                self.next = next;
            }
        }
        impl Drop for TrackedNode {
            fn drop(&mut self) {
                self.counts.borrow_mut()[self.id] += 1;
                if self.panic_on_drop {
                    panic!("intentional drop panic on node {}", self.id);
                }
            }
        }

        let counts = Rc::new(RefCell::new(vec![0usize; 150]));
        let mut list = BlockAllocatedLinkedList::<TrackedNode>::default();
        for id in 0..150usize {
            list.push_back(TrackedNode {
                id,
                next: None,
                panic_on_drop: false,
                counts: Rc::clone(&counts),
            });
        }
        assert_eq!(list.retained_chunk_count(), 3);
        let collected: Vec<usize> = unsafe { list.iter() }.map(|n| n.id).collect();
        assert_eq!(collected, (0..150usize).collect::<Vec<_>>());
        let first_chunk_ptr = list.chunks[0].as_ptr() as usize;
        list.clear();
        assert!(list.is_empty());
        assert_eq!(list.retained_chunk_count(), 3);
        assert!(counts.borrow().iter().all(|&c| c == 1));

        // Frame 2 reuses retained chunks with zero new allocations.
        for id in 0..150usize {
            list.push_back(TrackedNode {
                id,
                next: None,
                panic_on_drop: false,
                counts: Rc::clone(&counts),
            });
        }
        assert_eq!(list.retained_chunk_count(), 3);
        assert_eq!(list.chunks[0].as_ptr() as usize, first_chunk_ptr);
        list.clear();
        assert!(counts.borrow().iter().all(|&c| c == 2));

        // Stale-mark and foreign-mark rejection: a mark captured before `reset()` or
        // from a different allocator must NEVER rewind into a live allocation even when
        // allocation counts match.
        {
            let mut a = TrivialBlockAllocator::with_capacity_in_bytes(DEFAULT_SLAB_BYTES);
            let mut b = TrivialBlockAllocator::with_capacity_in_bytes(DEFAULT_SLAB_BYTES);
            let _one_byte = a.make(0x11u8);
            let stale_mark = a.mark();
            a.reset();
            let live_pair = a.make([0xAAu8, 0xBBu8]);
            // Stale mark from before `reset()` must be rejected.
            a.rewind_to(stale_mark);
            let next_byte = a.make(0xCCu8);
            assert_eq!(unsafe { *live_pair }, [0xAA, 0xBB]);
            assert_eq!(unsafe { *next_byte }, 0xCC);
            // Foreign mark from `b` must be rejected by `a`.
            let _b_one = b.make(0x22u8);
            let _b_two = b.make(0x33u8);
            let foreign_mark = b.mark();
            a.rewind_to(foreign_mark);
            let after_foreign = a.make(0xDDu8);
            assert_eq!(unsafe { *live_pair }, [0xAA, 0xBB]);
            assert_eq!(unsafe { *next_byte }, 0xCC);
            assert_eq!(unsafe { *after_foreign }, 0xDD);
        }

        // Unwind safety: a panicking node destructor during `clear()`, `Drop`, or
        // `push_back()` linking must still drop all nodes once and never leak.
        #[cfg(panic = "unwind")]
        {
            // Pending node dropped if `set_next_ptr` panics during `push_back`.
            struct PanicLinkNode {
                id: usize,
                next: Option<core::ptr::NonNull<PanicLinkNode>>,
                panic_on_link: bool,
                counts: Rc<RefCell<Vec<usize>>>,
            }
            impl Drop for PanicLinkNode {
                fn drop(&mut self) {
                    self.counts.borrow_mut()[self.id] += 1;
                }
            }
            impl NextPtrNode for PanicLinkNode {
                fn next_ptr(&self) -> Option<core::ptr::NonNull<Self>> {
                    self.next
                }
            }
            impl NextPtrNodeMut for PanicLinkNode {
                fn set_next_ptr(&mut self, next: Option<core::ptr::NonNull<Self>>) {
                    if self.panic_on_link {
                        panic!("intentional set_next_ptr panic");
                    }
                    self.next = next;
                }
            }
            let link_counts = Rc::new(RefCell::new(vec![0usize; 2]));
            {
                let mut link_list = BlockAllocatedLinkedList::<PanicLinkNode>::default();
                link_list.push_back(PanicLinkNode {
                    id: 0,
                    next: None,
                    panic_on_link: true,
                    counts: Rc::clone(&link_counts),
                });
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    link_list.push_back(PanicLinkNode {
                        id: 1,
                        next: None,
                        panic_on_link: false,
                        counts: Rc::clone(&link_counts),
                    });
                }));
                assert!(res.is_err(), "expected set_next_ptr to panic");
                // Pending node 1 must already have dropped during unwind; node 0 still live.
                assert_eq!(*link_counts.borrow(), vec![0, 1]);
            }
            assert_eq!(
                *link_counts.borrow(),
                vec![1, 1],
                "both existing and rejected pending node must drop once"
            );
            let unwind_counts = Rc::new(RefCell::new(vec![0usize; 5]));
            {
                let mut unwind_list = BlockAllocatedLinkedList::<TrackedNode>::default();
                for id in 0..5usize {
                    unwind_list.push_back(TrackedNode {
                        id,
                        next: None,
                        panic_on_drop: id == 2,
                        counts: Rc::clone(&unwind_counts),
                    });
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    unwind_list.clear();
                }));
                assert!(result.is_err(), "expected node 2 destructor to panic");
                assert!(unwind_list.is_empty());
                // `unwind_list` drops here — must NOT re-drop any node.
            }
            assert_eq!(
                *unwind_counts.borrow(),
                vec![1, 1, 1, 1, 1],
                "every node must be dropped once across panicking clear() + Drop"
            );

            // Unwind safety on Drop itself: panicking during `drop(list)` must drop remaining
            // nodes once AND let `Vec<LinkedListChunk<T>>` deallocate every chunk cleanly.
            let drop_unwind_counts = Rc::new(RefCell::new(vec![0usize; 5]));
            let drop_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut drop_list = BlockAllocatedLinkedList::<TrackedNode>::default();
                for id in 0..5usize {
                    drop_list.push_back(TrackedNode {
                        id,
                        next: None,
                        panic_on_drop: id == 1,
                        counts: Rc::clone(&drop_unwind_counts),
                    });
                }
                drop(drop_list);
            }));
            assert!(
                drop_result.is_err(),
                "expected node 1 destructor to panic on drop"
            );
            assert_eq!(
                *drop_unwind_counts.borrow(),
                vec![1, 1, 1, 1, 1],
                "every node must be dropped once when drop(list) unwinds"
            );

            // Unwind safety for `TrivialBlockAllocator`: panicking `make<T>` destructor during
            // `drop(arena)` must still drop remaining `make<T>` values once AND release slabs.
            struct PanickingArenaItem {
                id: usize,
                panic_on_drop: bool,
                counts: Rc<RefCell<Vec<usize>>>,
            }
            impl Drop for PanickingArenaItem {
                fn drop(&mut self) {
                    self.counts.borrow_mut()[self.id] += 1;
                    if self.panic_on_drop {
                        panic!("intentional arena item drop panic");
                    }
                }
            }
            let arena_unwind_counts = Rc::new(RefCell::new(vec![0usize; 4]));
            let arena_drop_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut unwind_arena =
                    TrivialBlockAllocator::with_capacity_in_bytes(DEFAULT_SLAB_BYTES);
                for id in 0..4usize {
                    unwind_arena.make(PanickingArenaItem {
                        id,
                        panic_on_drop: id == 2,
                        counts: Rc::clone(&arena_unwind_counts),
                    });
                }
                drop(unwind_arena);
            }));
            assert!(
                arena_drop_result.is_err(),
                "expected arena item 2 destructor to panic on drop"
            );
            assert_eq!(
                *arena_unwind_counts.borrow(),
                vec![1, 1, 1, 1],
                "every arena item must be dropped once when drop(arena) unwinds"
            );
        }

        // Explicit `release_storage()` frees all retained slabs and chunks.
        let mut release_arena = TrivialBlockAllocator::with_capacity_in_bytes(DEFAULT_SLAB_BYTES);
        release_arena.make(42u32);
        assert!(release_arena.retained_slab_count() >= 1);
        release_arena.release_storage();
        assert!(release_arena.empty());
        assert_eq!(release_arena.retained_slab_count(), 0);

        list.release_storage();
        assert_eq!(list.retained_chunk_count(), 0);
    }
}
