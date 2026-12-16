//! Minimal allocator surface for `wasm32-unknown-unknown`.
//!
//! `wasm32-unknown-unknown` ships no libc, while the legacy C-ABI `luau_compile`
//! entry point allocates its output buffer with `malloc` and downstream wasm
//! callers release it via `wasm_libc::free`. On libc-bearing wasm targets (e.g.
//! `wasm32-wasip1`) the allocator shims are gated off so they do not clash with
//! wasi-libc.
//!
//! Each allocation reserves a 16-byte size header immediately before the
//! returned pointer so `free(ptr)` can reconstruct the original layout safely.

#![cfg(target_arch = "wasm32")]

use core::ffi::c_void;

/// Bytes reserved before every user pointer to record the block's user size.
const HEADER: usize = 16;

/// `malloc(size)` — allocate `size` bytes (size-prefixed).
///
/// # Safety
/// Standard C `malloc` contract; returns null on allocation failure or size overflow.
#[cfg(target_os = "unknown")]
#[no_mangle]
pub unsafe extern "C" fn malloc(size: usize) -> *mut c_void {
    if size == 0 {
        return malloc(1);
    }
    let Some(total) = size.checked_add(HEADER) else {
        return core::ptr::null_mut();
    };
    let layout = match core::alloc::Layout::from_size_align(total, HEADER) {
        Ok(l) => l,
        Err(_) => return core::ptr::null_mut(),
    };
    let base = alloc::alloc::alloc(layout);
    if base.is_null() {
        return core::ptr::null_mut();
    }
    *(base as *mut usize) = size;
    base.add(HEADER) as *mut c_void
}

/// `free(ptr)` — release a block previously returned by [`malloc`].
///
/// # Safety
/// `ptr` must be null or a pointer previously returned by [`malloc`] that has not
/// already been freed.
#[cfg(target_os = "unknown")]
#[no_mangle]
pub unsafe extern "C" fn free(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    let base = (ptr as *mut u8).sub(HEADER);
    let size = *(base as *mut usize);
    if let Some(total) = size.checked_add(HEADER) {
        if let Ok(layout) = core::alloc::Layout::from_size_align(total, HEADER) {
            alloc::alloc::dealloc(base, layout);
        }
    }
}
