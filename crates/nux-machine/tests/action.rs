//! An action is a transaction: reads see the values from before it, writes
//! land together, derives are recomputed after, and a tripped check lands
//! nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::{Body, FaultCode, State, TripKind, run_action};
use primer_plan::limits::MAX_STATE_SIZE;
use primer_plan::{Builder, Builtin, LoadError, Plan, Provides, SlotId, Value};

fn number(n: f64) -> Value {
    Value::number(n).unwrap()
}

fn load(b: Builder) -> Plan {
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

#[test]
fn an_action_that_swaps_two_slots_reads_the_old_values() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let c = b.slot("b", num, |e| {
        e.number(2.0);
    });
    let swap = b.action("swap", &[], &[a, c], |e| {
        e.slot(c).store(a);
        e.slot(a).store(c);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();

    let outcome = run_action(&plan, &mut state, swap, vec![]).unwrap();
    assert_eq!(state.slot(a), Some(&number(2.0)));
    assert_eq!(state.slot(c), Some(&number(1.0)));
    assert_eq!(outcome.writes, vec![(a, number(2.0)), (c, number(1.0))]);

    run_action(&plan, &mut state, swap, vec![]).unwrap();
    assert_eq!(state.slots(), &[number(1.0), number(2.0)]);
}

/// Scenario 5.2 without the store's call: `buy` clears `failed`,
/// `mark_failed` sets it, and the line the paywall is handed reads it fresh.
#[test]
fn buy_and_mark_failed_from_scenario_5_2() {
    let mut b = Builder::new("app", "paywall", 1);
    let boolean = b.boolean();
    let text = b.text();
    let failed = b.slot("failed", boolean, |e| {
        e.boolean(false);
    });
    let line = b.derive("line", text, |e| {
        e.if_else(
            |e| {
                e.slot(failed);
            },
            |e| {
                e.text("That didn't go through");
            },
            |e| {
                e.text("");
            },
        );
    });
    let buy = b.action("buy", &[], &[failed], |e| {
        e.boolean(false).store(failed);
    });
    let mark_failed = b.action("mark_failed", &[], &[failed], |e| {
        e.boolean(true).store(failed);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    assert_eq!(state.derive(line), Some(&Value::text("")));

    run_action(&plan, &mut state, buy, vec![]).unwrap();
    assert_eq!(state.slot(failed), Some(&Value::Bool(false)));
    assert_eq!(state.derive(line), Some(&Value::text("")));

    run_action(&plan, &mut state, mark_failed, vec![]).unwrap();
    assert_eq!(state.slot(failed), Some(&Value::Bool(true)));
    assert_eq!(state.derive(line), Some(&Value::text("That didn't go through")));

    run_action(&plan, &mut state, buy, vec![]).unwrap();
    assert_eq!(state.slot(failed), Some(&Value::Bool(false)));
    assert_eq!(state.derive(line), Some(&Value::text("")));
}

#[test]
fn a_tripped_check_lands_nothing() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let double = b.derive("double", num, |e| {
        e.slot(a).number(2.0).multiply();
    });
    let oops = b.action("oops", &[], &[a], |e| {
        let scratch = e.local();
        e.number(5.0).store(a);
        e.none().unwrap().set_local(scratch);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let before = state.clone();

    let fault = run_action(&plan, &mut state, oops, vec![]).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.code.as_str(), "action.check");
    assert_eq!(fault.body, Some(Body::Action(oops)));
    assert_eq!(fault.trip.map(|trip| (trip.at, trip.kind)), Some((3, TripKind::UnwrapNone)));
    assert_eq!(state, before);
    assert_eq!(state.slot(a), Some(&number(1.0)));
    assert_eq!(state.derive(double), Some(&number(2.0)));
}

#[test]
fn a_derive_that_trips_after_an_action_lands_nothing() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let index = b.slot("index", num, |e| {
        e.number(0.0);
    });
    let picked = b.derive("picked", num, |e| {
        e.number(10.0).number(20.0).list(2).slot(index).item().unwrap();
    });
    let pick = b.action("pick", &[("i", num)], &[index], |e| {
        e.param(0).store(index);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();

    run_action(&plan, &mut state, pick, vec![number(1.0)]).unwrap();
    assert_eq!(state.derive(picked), Some(&number(20.0)));

    let before = state.clone();
    let fault = run_action(&plan, &mut state, pick, vec![number(5.0)]).unwrap_err();
    assert_eq!(fault.code, FaultCode::ActionCheck);
    assert_eq!(fault.body, Some(Body::Derive(picked)));
    assert_eq!(fault.trip.unwrap().kind, TripKind::UnwrapNone);
    assert_eq!(state, before);
}

#[test]
fn a_double_store_is_refused_at_the_commit() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let twice = b.action("twice", &[], &[a], |e| {
        e.number(2.0).store(a).number(3.0).store(a);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let before = state.clone();
    let fault = run_action(&plan, &mut state, twice, vec![]).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::StoredTwice(a));
    assert_eq!(state, before);
}

#[test]
fn a_store_on_each_path_of_a_branch_is_one_store() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let boolean = b.boolean();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let set = b.action("set", &[("big", boolean)], &[a], |e| {
        let other = e.label();
        let end = e.label();
        e.param(0).jump_if_false(other);
        e.number(2.0).store(a).jump(end);
        e.place(other).number(3.0).store(a);
        e.place(end);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    run_action(&plan, &mut state, set, vec![Value::Bool(true)]).unwrap();
    assert_eq!(state.slot(a), Some(&number(2.0)));
    run_action(&plan, &mut state, set, vec![Value::Bool(false)]).unwrap();
    assert_eq!(state.slot(a), Some(&number(3.0)));
}

#[test]
fn a_value_of_the_wrong_type_is_refused_at_the_commit() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let wrong = b.action("wrong", &[], &[a], |e| {
        e.text("one").store(a);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let before = state.clone();
    let fault = run_action(&plan, &mut state, wrong, vec![]).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::DoesNotFit);
    assert_eq!(state, before);
}

#[test]
fn arguments_that_do_not_match_the_parameters_are_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let a = b.slot("a", num, |e| {
        e.number(1.0);
    });
    let set = b.action("set", &[("to", num)], &[a], |e| {
        e.param(0).store(a);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    for args in [vec![], vec![Value::text("2")], vec![number(1.0), number(2.0)]] {
        let fault = run_action(&plan, &mut state, set, args).unwrap_err();
        assert_eq!(fault.trip.unwrap().kind, TripKind::BadArguments);
    }
    run_action(&plan, &mut state, set, vec![number(4.0)]).unwrap();
    assert_eq!(state.slot(a), Some(&number(4.0)));
}

#[test]
fn state_from_another_plan_is_refused() {
    let build = |start: f64| {
        let mut b = Builder::new("app", "exp", 1);
        let num = b.number();
        let a = b.slot("a", num, move |e| {
            e.number(start);
        });
        let set = b.action("set", &[], &[a], |e| {
            e.number(9.0).store(a);
        });
        (load(b), set)
    };
    let (first, set) = build(1.0);
    let (second, _) = build(2.0);
    let mut state = State::new(&second).unwrap();
    let fault = run_action(&first, &mut state, set, vec![]).unwrap_err();
    assert_eq!(fault.code.as_str(), "record.mismatch");
}

#[test]
fn a_plan_refused_for_what_it_needs_faults_with_plan_needs() {
    let mut b = Builder::new("app", "exp", 1);
    b.feature("haptics");
    let error = Plan::load(b.finish(), &Provides::nothing()).unwrap_err();
    assert!(matches!(error, LoadError::Needs(_)));
    assert_eq!(FaultCode::for_load(&error).as_str(), "plan.needs");
}

/// Run `test` on a thread with a 2 MiB stack, as on a phone's secondary
/// thread: a recursion over a deep value would overflow it and abort.
fn on_small_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_deeply_nested_argument_is_refused_without_overflowing_the_stack() {
    on_small_stack(|| {
        let mut b = Builder::new("app", "exp", 1);
        let num = b.number();
        let maybe = b.optional(num);
        let a = b.slot("a", num, |e| {
            e.number(1.0);
        });
        let take = b.action("take", &[("v", maybe)], &[a], |e| {
            e.number(2.0).store(a);
        });
        let plan = load(b);
        let mut state = State::new(&plan).unwrap();
        let before = state.clone();
        let mut deep = Value::None;
        for _ in 0..100_000 {
            deep = Value::some(deep);
        }
        let fault = run_action(&plan, &mut state, take, vec![deep]).unwrap_err();
        assert_eq!(fault.trip.unwrap().kind, TripKind::BadArguments);
        assert_eq!(state, before);
    });
}

#[test]
fn a_text_argument_past_the_size_rule_is_refused() {
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let t = b.slot("t", text, |e| {
        e.text("");
    });
    let set = b.action("set", &[("to", text)], &[t], |e| {
        e.param(0).store(t);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    run_action(&plan, &mut state, set, vec![Value::text("x".repeat(65_535))]).unwrap();
    let fault = run_action(&plan, &mut state, set, vec![Value::text("x".repeat(65_536))]).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadArguments);
}

/// A text of `len` bytes is a value of size `len + 1`.
const BIG: usize = 60_000;
const BIG_SIZE: u32 = BIG as u32 + 1;

/// How many values of `BIG_SIZE` fit in a state.
fn fitting() -> u32 {
    MAX_STATE_SIZE / BIG_SIZE
}

#[test]
fn a_state_past_its_total_size_faults() {
    // Every value is inside the size rule; together they are past the
    // state's total.
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let big = "x".repeat(BIG);
    for n in 0..=fitting() {
        b.slot(&format!("s{n}"), text, |e| {
            e.text(&big);
        });
    }
    let plan = load(b);
    let fault = State::new(&plan).unwrap_err();
    assert_eq!(fault.body, Some(Body::SlotStart(SlotId(fitting()))));
    assert_eq!(fault.trip.unwrap().kind, TripKind::StateLimit);
}

#[test]
fn an_action_whose_held_writes_pass_the_total_faults_and_lands_nothing() {
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let slots: Vec<SlotId> = (0..=fitting())
        .map(|n| {
            b.slot(&format!("s{n}"), text, |e| {
                e.text("");
            })
        })
        .collect();
    let big = "x".repeat(BIG);
    let fill = b.action("fill", &[], &slots, |e| {
        for slot in &slots {
            e.text(&big).store(*slot);
        }
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let before = state.clone();
    let fault = run_action(&plan, &mut state, fill, vec![]).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::StateLimit);
    assert_eq!(state, before);
}

#[test]
fn an_action_whose_writes_take_the_state_past_its_total_faults_and_lands_nothing() {
    // Half the state starts full; the action fills the other half. Each
    // half is inside the total, so only the state after the commit is not.
    let half = fitting() / 2 + 1;
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let big = "x".repeat(BIG);
    for n in 0..half {
        b.slot(&format!("full{n}"), text, |e| {
            e.text(&big);
        });
    }
    let empty: Vec<SlotId> = (0..half)
        .map(|n| {
            b.slot(&format!("empty{n}"), text, |e| {
                e.text("");
            })
        })
        .collect();
    let fill = b.action("fill", &[], &empty, |e| {
        for slot in &empty {
            e.text(&big).store(*slot);
        }
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let before = state.clone();
    let fault = run_action(&plan, &mut state, fill, vec![]).unwrap_err();
    assert_eq!(fault.body, Some(Body::Action(fill)));
    assert_eq!(fault.trip.unwrap().kind, TripKind::StateLimit);
    assert_eq!(state, before);
}

#[test]
fn the_work_of_a_transaction_is_bounded_across_its_bodies() {
    // Each derive copies a large constant and takes its length: a little
    // work each, past the limit together.
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let items = b.constant(Value::List(vec![Value::Bool(true); BIG]));
    for n in 0..80 {
        b.derive(&format!("d{n}"), num, |e| {
            e.raw(primer_plan::Instr::Const(items)).call(Builtin::Length);
        });
    }
    let plan = load(b);
    let fault = State::new(&plan).unwrap_err();
    assert!(matches!(fault.body, Some(Body::Derive(_))), "{fault:?}");
    assert_eq!(fault.trip.unwrap().kind, TripKind::StepLimit);
}

#[test]
fn an_action_storing_many_slots_commits_in_linear_time() {
    // Checking each store against every declared write and every earlier
    // store is billions of comparisons here.
    const SLOTS: usize = 60_000;
    let mut b = Builder::new("app", "exp", 1);
    let num = b.number();
    let slots: Vec<SlotId> = (0..SLOTS)
        .map(|_| {
            b.slot("s", num, |e| {
                e.number(0.0);
            })
        })
        .collect();
    // Declared in reverse: the builder lists them in slot order.
    let reversed: Vec<SlotId> = slots.iter().rev().copied().collect();
    let fill = b.action("fill", &[], &reversed, |e| {
        for slot in &slots {
            e.number(1.0).store(*slot);
        }
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let started = std::time::Instant::now();
    let outcome = run_action(&plan, &mut state, fill, vec![]).unwrap();
    assert!(started.elapsed().as_secs() < 5, "the commit took {:?}", started.elapsed());
    assert_eq!(outcome.writes.len(), SLOTS);
    assert!(state.slots().iter().all(|value| *value == number(1.0)));
}

#[test]
fn many_values_of_an_enum_of_many_words_are_admitted_in_linear_time() {
    // Lists of an enum's last words as arguments, in an enum of 100,000
    // words: finding each value by reading the enum's words in turn is
    // three billion comparisons here, and a binary search of its words in
    // text order is about half a million, well inside the limit on a busy
    // unoptimized build.
    const WORDS: u32 = 100_000;
    const EACH: u32 = 2_000;
    let mut b = Builder::new("app", "exp", 1);
    let words = b.enumeration(&[]);
    let list = b.list(words);
    let names: Vec<String> = (0..16).map(|n| format!("p{n}")).collect();
    let params: Vec<(&str, primer_plan::TypeId)> = names.iter().map(|n| (n.as_str(), list)).collect();
    let take = b.action("take", &params, &[], |_| {});
    // By hand: the builder looks each new string up among those before it.
    let mut t = b.finish();
    let start = t.enum_values.len() as u32;
    for n in 0..WORDS {
        t.enum_values.push(primer_plan::EnumValueRow { of: words, name: primer_plan::StrId(t.strings.len() as u32) });
        t.strings.push(format!("w{n}"));
    }
    t.types[words.0 as usize] = primer_plan::TypeKind::Enum { values: primer_plan::Rows::new(start, WORDS) };
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    let mut state = State::new(&plan).unwrap();
    let items: Vec<Value> = (WORDS - EACH..WORDS).map(|n| Value::text(format!("w{n}"))).collect();
    let started = std::time::Instant::now();
    run_action(&plan, &mut state, take, vec![Value::List(items); 16]).unwrap();
    assert!(started.elapsed().as_secs() < 5, "admitting took {:?}", started.elapsed());
    // A word that is none of the enum's is refused.
    let fault = run_action(&plan, &mut state, take, vec![Value::List(vec![Value::text("w100000")]); 16]).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadArguments);
}

#[test]
fn arguments_past_the_event_size_are_refused_before_their_work() {
    // A no-op action with many large parameters: each argument is inside the
    // size rule, and together they are past `MAX_EVENT_SIZE`, so they are
    // refused as soon as the total passes it, long before the budget.
    let mut b = Builder::new("app", "exp", 1);
    let text = b.text();
    let a = b.slot("a", text, |e| {
        e.text("");
    });
    let names: Vec<String> = (0..80).map(|n| format!("p{n}")).collect();
    let params: Vec<(&str, primer_plan::TypeId)> = names.iter().map(|n| (n.as_str(), text)).collect();
    let noop = b.action("noop", &params, &[a], |_| {});
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();
    let before = state.clone();
    let args = vec![Value::text("x".repeat(BIG)); 80];
    let fault = run_action(&plan, &mut state, noop, args).unwrap_err();
    assert_eq!(fault.trip.unwrap().kind, TripKind::BadArguments);
    assert_eq!(state, before);
}

#[test]
fn builtin_append_appends_and_enforces_value_size_and_depth_limits() {
    use primer_plan::limits::{MAX_VALUE_DEPTH, MAX_VALUE_SIZE};

    // 1. Normal append and value-size limit enforcement (TripKind::ValueLimit, never silent truncation).
    let mut b = Builder::new("app", "append", 1);
    let text = b.text();
    let list_text = b.list(text);
    let xs = b.slot("xs", list_text, |e| {
        e.list(0);
    });
    let push_item = b.action("push_item", &[("v", text)], &[xs], |e| {
        e.slot(xs).param(0).call(Builtin::Append).store(xs);
    });
    let plan = load(b);
    let mut state = State::new(&plan).unwrap();

    run_action(&plan, &mut state, push_item, vec![Value::text("first")]).unwrap();
    run_action(&plan, &mut state, push_item, vec![Value::text("second")]).unwrap();
    assert_eq!(
        state.slot(xs),
        Some(&Value::List(vec![Value::text("first"), Value::text("second")]))
    );

    // Fill near MAX_VALUE_SIZE, then attempt an append that pushes past MAX_VALUE_SIZE.
    let chunk = "x".repeat(20_000);
    let mut overflow_tripped = false;
    for _ in 0..8 {
        let before = state.clone();
        match run_action(&plan, &mut state, push_item, vec![Value::text(chunk.as_str())]) {
            Ok(_) => {}
            Err(fault) => {
                assert_eq!(fault.body, Some(Body::Action(push_item)));
                assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
                assert_eq!(state, before, "overflowing append must roll back cleanly without truncation");
                overflow_tripped = true;
                break;
            }
        }
    }
    assert!(overflow_tripped, "appending past MAX_VALUE_SIZE ({MAX_VALUE_SIZE}) must trip ValueLimit");

    // 2. Depth limit enforcement: build a deeply nested list whose element is at depth MAX_VALUE_DEPTH
    //    so wrapping it inside an outer list via Builtin::Append exceeds MAX_VALUE_DEPTH.
    let mut b2 = Builder::new("app", "append_depth", 1);
    let mut cur = b2.number();
    // Each list layer adds 1 depth; MAX_VALUE_DEPTH layers of List<...> around Number
    // gives element depth MAX_VALUE_DEPTH (admitted), and appending it into List<cur>
    // pushes depth to MAX_VALUE_DEPTH + 1 -> TripKind::ValueLimit.
    for _ in 0..(MAX_VALUE_DEPTH - 1) {
        cur = b2.list(cur);
    }
    let outer_list = b2.list(cur);
    let deep_const = {
        let mut v = number(1.0);
        for _ in 0..(MAX_VALUE_DEPTH - 1) {
            v = Value::List(vec![v]);
        }
        assert_eq!(v.measure().unwrap().depth, MAX_VALUE_DEPTH);
        b2.constant(v)
    };
    let bag = b2.slot("bag", outer_list, |e| {
        e.list(0);
    });
    let push_deep = b2.action("push_deep", &[], &[bag], |e| {
        e.slot(bag).raw(primer_plan::Instr::Const(deep_const)).call(Builtin::Append).store(bag);
    });
    let plan2 = load(b2);
    let mut state2 = State::new(&plan2).unwrap();
    let before2 = state2.clone();
    let fault = run_action(&plan2, &mut state2, push_deep, vec![]).unwrap_err();
    assert_eq!(fault.body, Some(Body::Action(push_deep)));
    assert_eq!(fault.trip.unwrap().kind, TripKind::ValueLimit);
    assert_eq!(state2, before2);
}
