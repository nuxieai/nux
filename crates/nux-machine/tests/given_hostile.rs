//! Values given beside a copy come from outside, so they are held to the
//! crate's rule for what arrives from outside (`primer_plan::limits`): each is
//! measured, a walk that stops at the size rule, before it is type checked
//! or kept, so no work or memory goes past that rule however large the
//! value is. The work a step charges for them is held to the same rule in
//! the crate's own tests (`src/tests.rs`).
//!
//! UNIV-7749 review round 3, finding 2, by its input: a list given for a
//! saved list slot with far more items than one value may hold. Measured
//! first, the walk stops past `MAX_VALUE_SIZE` items; type checked first,
//! the check queues every item before it counts one.
//!
//! Oracle: the bytes this thread asks the allocator for while the value is
//! looked at, against what a measure that stops at the size rule needs. The
//! rule is `primer_plan::limits`' "measured and bounded before it is copied,
//! type checked or stored".
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use nux_machine::{Counts, EventKind, GivenValue, Held, Known, Moment, RecordId, Side, Trigger, View, begin, could_be_given, step};
use primer_plan::limits::MAX_VALUE_SIZE;
use primer_plan::{Builder, Plan, Provides, SlotId, TaskSchedule, Value};

/// The system's allocator, counting the bytes each thread asks of it, so
/// a test reads what its own work allocated while others run beside it.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call is passed to the system's allocator unchanged; the
// count is a thread's own cell, which allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get().saturating_add(layout.size())));
        // SAFETY: as the caller's contract for `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as the caller's contract for `dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|count| count.set(count.get().saturating_add(new_size)));
        // SAFETY: as the caller's contract for `realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The bytes this thread allocates while `work` runs, and what it gives.
fn allocated<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATED.with(Cell::get);
    let out = work();
    (out, ALLOCATED.with(Cell::get).saturating_sub(before))
}

/// Items in the list given: thirty times what one value may hold.
const ITEMS: usize = 30 * MAX_VALUE_SIZE as usize;

/// The most a measure that stops at the size rule asks for: its queue of
/// at most `MAX_VALUE_SIZE + 1` entries of a reference and a depth, grown
/// by doubling, so at most twice that, with room to spare for the rest of
/// what the step allocates on a plan this small. A type check that queues
/// every item first asks for `ITEMS` entries of a reference and a type,
/// many times more.
const BOUND: usize = 8 * (MAX_VALUE_SIZE as usize + 1) * 16;

/// A plan with one saved slot, `l`, a list of numbers, starting empty; an
/// entry that does nothing; and `open`, always armed and due only after a
/// long time, so a record stays open.
fn plan() -> (Plan, SlotId) {
    let mut b = Builder::new("app", "given-hostile", 1);
    let number = b.number();
    let list = b.list(number);
    let l = b.slot("l", list, |e| {
        e.list(0);
    });
    b.slot_saved(l);
    let idle = b.action("idle", &[], &[], |_| {});
    b.entry(idle, &[]);
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(1_000_000_000), idle);
    (Plan::load(b.finish(), &Provides::nothing()).unwrap(), l)
}

fn huge() -> Value {
    Value::List(vec![Value::number(0.0).unwrap(); ITEMS])
}

/// The host's filter, `could_be_given`, on the list: held, and what it
/// allocates stays inside what a measure that stops at the size rule needs.
#[test]
fn a_huge_list_asked_whether_it_could_be_given_is_measured_first() {
    let (plan, l) = plan();
    let value = huge();
    let (could, bytes) = allocated(|| could_be_given(&plan, l, &value));
    assert!(!could, "a list past what one value holds could be given to no copy");
    assert!(bytes <= BOUND, "{bytes} bytes allocated, past {BOUND}");
}

/// A copy's `arrive` given the list: the step is taken, the slot keeps
/// what it held, and what the step allocates stays inside the same bound.
#[test]
fn a_huge_list_given_beside_a_copy_is_measured_first_and_held() {
    let (plan, l) = plan();
    let known = Known::start(plan.tables()).unwrap();
    let trigger = Trigger::Api { fields: vec![] };
    let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), primer_plan::EntryId(0), &trigger, Side::Client, Moment(0), RecordId(1), None).unwrap();
    let started = step(&plan, begun.record, View::default(), begun.event).record;
    let event = nux_machine::Event {
        now: Moment(10),
        side: Side::Client,
        plan: plan.name(),
        generation: started.generation(),
        kind: EventKind::Arrive {
            items: Vec::new(),
            given: vec![GivenValue { slot: l, value: huge(), changed: Moment(5) }],
        },
    };
    let held = started.slot(l).cloned();
    let (arrived, bytes) = allocated(|| step(&plan, started, View::default(), event).record);
    assert_eq!(arrived.now(), Some(Moment(10)), "the arrive is taken");
    assert_eq!(arrived.slot(l).cloned(), held, "the slot keeps what it held");
    assert!(bytes <= BOUND, "{bytes} bytes allocated, past {BOUND}");
}

/// A hostile list after the given-values budget is spent: sixty saved text
/// slots given sixty texts of the largest size (`MAX_VALUE_SIZE` = 65,536
/// units) spend the given-values share of the step budget after laying the
/// first fifteen (`s0..s14`), followed by a huge list (`ITEMS` numbers, 30
/// times `MAX_VALUE_SIZE`) for a saved list slot `l` and 100,000 extra
/// entries. Once the budget is spent, the remaining list is held without
/// being walked: the `arrive` is taken, the record does not fault, `s0..s14`
/// are laid, `s15..s59` and `l` keep what the copy held, and allocations
/// stay well inside `BOUND`.
///
/// Oracle: `primer_plan::limits` ("measured and bounded before it is copied,
/// type checked or stored") and Levi's limits rule (2026-11-29; 2026-12-05):
/// values past the budget are held unwalked, never faulted.
#[test]
fn a_hostile_tail_after_the_budget_is_spent_is_held_with_bounded_allocation() {
    let mut b = Builder::new("app", "given-hostile-tail", 1);
    let text = b.text();
    let number = b.number();
    let list = b.list(number);
    let slots: Vec<SlotId> = (0..60)
        .map(|i| {
            let slot = b.slot(&format!("s{i}"), text, |e| {
                e.text("");
            });
            b.slot_saved(slot);
            slot
        })
        .collect();
    let l = b.slot("l", list, |e| {
        e.list(0);
    });
    b.slot_saved(l);
    let idle = b.action("idle", &[], &[], |_| {});
    b.entry(idle, &[]);
    b.task(
        "open",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(1_000_000_000),
        idle,
    );
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let known = Known::start(plan.tables()).unwrap();
    let trigger = Trigger::Api { fields: vec![] };
    let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), primer_plan::EntryId(0), &trigger, Side::Client, Moment(0), RecordId(1), None).unwrap();
    let started = step(&plan, begun.record, View::default(), begun.event).record;
    let max_text = Value::text("x".repeat(MAX_VALUE_SIZE as usize - 1));
    assert_eq!(max_text.size(), Some(MAX_VALUE_SIZE));

    let mut given: Vec<GivenValue> = Vec::with_capacity(60 + 1 + 100_000);
    for slot in &slots {
        given.push(GivenValue {
            slot: *slot,
            value: max_text.clone(),
            changed: Moment(5),
        });
    }
    given.push(GivenValue {
        slot: l,
        value: huge(),
        changed: Moment(5),
    });
    for _ in 0..100_000 {
        given.push(GivenValue {
            slot: SlotId(999),
            value: Value::Bool(true),
            changed: Moment(5),
        });
    }
    let event = nux_machine::Event {
        now: Moment(10),
        side: Side::Client,
        plan: plan.name(),
        generation: started.generation(),
        kind: EventKind::Arrive { items: Vec::new(), given },
    };
    let (arrived, bytes) = allocated(|| step(&plan, started, View::default(), event).record);
    assert_eq!(arrived.now(), Some(Moment(10)), "the arrive is taken");
    assert_eq!(arrived.ended(), None, "the record does not fault");
    for (index, slot) in slots.iter().enumerate() {
        let expected = if index < 15 { max_text.clone() } else { Value::text("") };
        assert_eq!(arrived.slot(*slot), Some(&expected), "slot s{index}");
    }
    assert_eq!(arrived.slot(l), Some(&Value::List(Vec::new())), "the huge list in the tail is held");
    assert!(bytes <= BOUND, "{bytes} bytes allocated, past {BOUND}");
}
