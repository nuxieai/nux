//! Naming a plan hashes its dump as it is written: the dump is never held in
//! memory. This binary counts every allocation, so it holds one test only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use primer_plan::limits::MAX_PLAN_SIZE;
use primer_plan::{Builder, Plan, Provides};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed straight to the system allocator; the
// counters only observe sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
        PEAK.fetch_max(live, Ordering::SeqCst);
        // SAFETY: the caller's layout is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::SeqCst);
        // SAFETY: `ptr` came from `alloc` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// FNV-1a 64, as the name is defined.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[test]
fn naming_a_plan_does_not_hold_its_dump() {
    // Strings of control characters: each byte dumps as six.
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    b.slot("a", num, |e| {
        e.number(1.0);
    });
    let mut tables = b.finish();
    let count = (MAX_PLAN_SIZE / 65_536) as usize - 1;
    tables.strings.extend((0..count).map(|n| {
        let mut text = "\u{1f}".repeat(65_534);
        text.push(char::from(b'a' + (n % 26) as u8));
        text
    }));

    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let plan = Plan::load(tables, &Provides::nothing()).unwrap();
    let extra = PEAK.load(Ordering::SeqCst).saturating_sub(before);
    // The dump is about 24 MiB; loading and naming hold far less.
    assert!(extra < 1 << 20, "loading held {extra} bytes more");

    // The streamed name is the hash of the dump.
    assert_eq!(plan.name().0, fnv1a(plan.dump().as_bytes()));
}
