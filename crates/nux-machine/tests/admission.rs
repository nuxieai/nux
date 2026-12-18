//! Admitting a plan (`load_plan` past `Plan::load`) is charged to one
//! budget, `MAX_ADMISSION_WORK`: many routes over a large state copy
//! nothing per route, and a plan whose routes together need more than the
//! budget is refused, named at the route where it ran out.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use nux_machine::load_plan;
use primer_plan::{Builder, LoadError, Presentation, Problem, Provides, Table, Tables};

/// Counts the bytes this thread allocates.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call goes straight to `System`; the count is a plain
// thread-local cell with a const initializer, which allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|n| n.set(n.get().saturating_add(layout.size())));
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|n| n.set(n.get().saturating_add(new_size)));
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn allocating<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATED.with(Cell::get);
    let out = f();
    (out, ALLOCATED.with(Cell::get).saturating_sub(before))
}

/// `slots` root slots, each a text of `bytes` bytes, and `routes` routes to
/// one component `Card`. With `label`, Card has a text prop that every
/// route fills with the first slot; without, Card has nothing at all.
fn wide(slots: usize, bytes: usize, routes: usize, label: bool) -> Tables {
    let mut b = Builder::new("app", "admission", 1);
    let text = b.text();
    let big = "x".repeat(bytes);
    let mut first = None;
    for k in 0..slots {
        let slot = b.slot(&format!("s{k}"), text, |e| {
            e.text(&big);
        });
        first.get_or_insert(slot);
    }
    let card = b.component("Card");
    let prop = label.then(|| b.value_prop(card, "label", text));
    for r in 0..routes {
        let route = b.route(&format!("r{r}"), card, Presentation::Push);
        if let Some(prop) = prop {
            b.fill_value(route, prop, |e| {
                e.slot(first.unwrap());
            });
        }
    }
    b.finish()
}

#[test]
fn many_routes_over_a_large_state_copy_nothing_per_route() {
    // About 1 MB of state, and 1000 routes to a component with nothing.
    let tables = wide(16, 60_000, 1_000, false);
    let size: usize = tables.strings.iter().map(String::len).sum::<usize>() + 16 * 60_000;
    let (loaded, bytes) = allocating(|| load_plan(tables, &Provides::nothing()));
    loaded.unwrap();
    // The plan and one new record, not a record per route.
    assert!(bytes < 16 * size, "{bytes} bytes for a plan of about {size}");
}

#[test]
fn routes_that_together_need_more_than_the_budget_are_refused() {
    // Each route copies a 30 kB text into its prop: well inside one route's
    // share of step 11, but a thousand of them are past the budget.
    assert!(load_plan(wide(1, 30_000, 20, true), &Provides::nothing()).is_ok());
    match load_plan(wide(1, 30_000, 1_000, true), &Provides::nothing()) {
        Err(LoadError::Malformed(m)) => {
            assert_eq!((m.table, m.field, m.problem), (Table::Routes, "admission", Problem::TooMuchWork), "{m}");
            assert!(m.row > 20 && m.row < 1_000, "{m}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}
