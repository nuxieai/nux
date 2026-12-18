//! A plan that loads makes a new record. A new record's start runs the
//! plan's code (its starting values and its derives over them), so the
//! tables' checks alone cannot promise it: `load_plan` works the start out
//! and refuses a plan whose new record would fail. Each case reaches one
//! limit `Record::new` enforces from code the tables' checks accept, and is
//! refused at that row; just inside each limit, the plan loads and makes a
//! record.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::{Effect, Event, EventKind, Moment, Record, RecordId, Side, View, load_plan, step};
use primer_plan::limits::{MAX_STATE_SIZE, MAX_STEPS, MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
use primer_plan::{Builder, Builtin, EntryId, LoadError, Plan, Presentation, Problem, Provides, Table, Tables, Value};

/// A plan with one route, and `build` adding its slots and derives.
fn tables(build: impl FnOnce(&mut Builder)) -> Tables {
    let mut b = Builder::new("app", "start", 1);
    build(&mut b);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    b.finish()
}

/// The tables' checks accept it, `load_plan` refuses it at `table` row `row`.
fn refused(what: &str, table: Table, row: u32, build: impl FnOnce(&mut Builder)) {
    let t = tables(build);
    assert!(Plan::load(t.clone(), &Provides::nothing()).is_ok(), "{what}: the tables' checks refuse it");
    match load_plan(t, &Provides::nothing()) {
        Err(LoadError::Malformed(m)) => {
            assert_eq!((m.problem, m.table, m.row), (Problem::StartTrips, table, row), "{what}: {m}");
        }
        other => panic!("{what}: {:?}", other.map(|_| ())),
    }
}

/// `load_plan` accepts it, and its new record is made.
fn loads(what: &str, build: impl FnOnce(&mut Builder)) {
    let plan = load_plan(tables(build), &Provides::nothing()).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    Record::new(&plan, RecordId(1)).unwrap_or_else(|e| panic!("{what}: {e:?}"));
}

/// A text of exactly `size` units.
fn text(size: u32) -> String {
    "x".repeat(size as usize - 1)
}

/// Slots of the largest value, as many as fit in the state, plus `more`.
fn big_slots(b: &mut Builder, more: u32) {
    let ty = b.text();
    for i in 0..MAX_STATE_SIZE / MAX_VALUE_SIZE - 1 + more {
        b.slot(&format!("s{i}"), ty, |e| {
            e.text(&text(MAX_VALUE_SIZE));
        });
    }
}

#[test]
fn starting_values_past_the_state_size_are_refused() {
    let full = MAX_STATE_SIZE / MAX_VALUE_SIZE;
    loads("slots that fill the state", |b| big_slots(b, 1));
    refused("one slot past the state", Table::Slots, full, |b| big_slots(b, 2));
    // Derives count in the state too.
    refused("a derive past the state", Table::Derives, 0, |b| {
        big_slots(b, 1);
        let ty = b.text();
        b.derive("d", ty, |e| {
            e.text("x");
        });
    });
}

#[test]
fn a_starting_value_past_the_value_size_is_refused() {
    let build = |extra: u32| {
        move |b: &mut Builder| {
            let ty = b.text();
            b.slot("s", ty, |e| {
                e.text(&text(MAX_VALUE_SIZE / 2)).text(&text(MAX_VALUE_SIZE / 2 + extra)).concat();
            });
        }
    };
    loads("a text of the largest size", build(1));
    refused("one byte past it", Table::Slots, 0, build(2));
}

#[test]
fn a_starting_value_nested_past_the_depth_is_refused() {
    let build = |depth: u32| {
        move |b: &mut Builder| {
            let mut ty = b.number();
            for _ in 1..depth {
                ty = b.optional(ty);
            }
            b.slot("s", ty, |e| {
                e.number(1.0);
                for _ in 1..depth {
                    e.some();
                }
            });
        }
    };
    loads("the deepest value", build(MAX_VALUE_DEPTH));
    refused("one deeper", Table::Slots, 0, build(MAX_VALUE_DEPTH + 1));
}

#[test]
fn derives_over_the_starting_values_past_the_work_budget_are_refused() {
    // Each derive filters a list of `len` items with every item of it: at
    // least `len` squared units of work. A new record's budget is a step's
    // and the room loading a record needs for its checks, well inside 64
    // steps' worth; this many derives are past it.
    let len: usize = 512;
    let rounds = 64 * (MAX_STEPS as usize / (len * len)) + 1;
    let build = |count: usize| {
        move |b: &mut Builder| {
            let number = b.number();
            let list_ty = b.list(number);
            let items = Value::List(vec![Value::number(1.0).unwrap(); len]);
            let s = b.slot("s", list_ty, |e| {
                e.constant(items);
            });
            for i in 0..count {
                b.derive(&format!("d{i}"), list_ty, |e| {
                    let a = e.local();
                    let c = e.local();
                    e.slot(s).filter(a, |e| {
                        e.slot(s).filter(c, |e| {
                            e.boolean(false);
                        });
                        e.call(Builtin::Length).number(0.0).greater();
                    });
                });
            }
        }
    };
    loads("one such derive", build(1));
    let t = tables(build(rounds));
    let Err(LoadError::Malformed(m)) = load_plan(t.clone(), &Provides::nothing()) else {
        panic!("past the budget: loaded");
    };
    assert!(Plan::load(t, &Provides::nothing()).is_ok());
    assert_eq!((m.problem, m.table), (Problem::StartTrips, Table::Derives));
}

/// Plans of many derives sharing one body, up to and past what a new
/// record's start works out in one step's budget: each plan `load_plan`
/// accepts makes a record that loads again as itself, and a start step
/// leaves a record that loads again as itself, asking for the wake the step
/// asked for. Loading does no more work than the step it repeats paid for.
#[test]
fn records_of_plans_at_the_work_limit_load_again_as_themselves() {
    let mut accepted = Vec::new();
    for count in [1_000usize, 10_000, 40_000, 100_000, 247_107] {
        let mut t = tables(|b| {
            let boolean = b.boolean();
            b.derive("d", boolean, |e| {
                e.boolean(true);
                for _ in 0..80 {
                    e.not();
                }
            });
        });
        let row = t.derives[0].clone();
        t.derives.resize(count, row);
        let Ok(plan) = load_plan(t, &Provides::nothing()) else {
            continue;
        };
        accepted.push(count);
        let record = Record::new(&plan, RecordId(1)).unwrap();
        assert_eq!(Record::load(&plan, record.save()).as_ref().ok(), Some(&record), "{count}: new");
        let event = Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Start { entry: EntryId(0), fields: vec![] },
        };
        let result = step(&plan, record, View::default(), event);
        let again = Record::load(&plan, result.record.save());
        assert_eq!(again.as_ref().ok(), Some(&result.record), "{count}: started, {again:?}");
        for effect in &result.effects {
            if let Effect::WakeAt { at } = effect {
                assert_eq!(*at, result.record.wake(), "{count}");
            }
        }
    }
    assert_eq!(accepted.first(), Some(&1_000), "{accepted:?}");
    assert_ne!(accepted.last(), Some(&247_107), "{accepted:?}");
}
