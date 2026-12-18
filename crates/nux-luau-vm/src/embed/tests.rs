//! The embedding API without bytecode (the crate has no compiler): handles,
//! userdata, host functions and continuations, threads, registry, app data
//! and the memory budget. Scripted checks (the interrupt, userdata types
//! from Lua, host yields under coroutines) are in `tools/luau-vm-diff`.
//!
//! The tests return `Result` instead of unwrapping: the crate denies the
//! panic lints in tests too.

use std::cell::Cell;
use std::rc::Rc;

use crate::{
    AnyUserData, CallStatus, Error, ErrorKind, Function, HostError, Limits, MultiValue, Table,
    ThreadState, Value, Vm,
};

type TestResult = Result<(), Error>;

fn fail(message: &str) -> Error {
    Error::Host(message.to_owned())
}

fn check(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(fail(message))
    }
}

/// Counts its drops: a userdata destructor.
struct Tracked(Rc<Cell<u32>>);

impl Drop for Tracked {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_add(1));
    }
}

#[test]
fn a_handle_keeps_its_object_alive_and_releases_it_on_drop() -> TestResult {
    let mut vm = Vm::new()?;
    vm.collect();
    let baseline = vm.memory_bytes();
    let t = vm.create_table()?;
    t.set(&mut vm, "x", 42.0)?;
    let inner = vm.create_table()?;
    t.set(&mut vm, "inner", &inner)?;
    drop(inner);
    for _ in 0..3 {
        let stats = vm.collect();
        check(stats.tables_freed == 0, "a rooted table was freed")?;
    }
    let x: f64 = t.get(&mut vm, "x")?;
    check(x == 42.0, "the field survived")?;
    let inner: Table = t.get(&mut vm, "inner")?;
    check(inner.raw_len(&vm)? == 0, "the inner table is readable")?;
    drop(inner);
    drop(t);
    let stats = vm.collect();
    check(stats.tables_freed == 2, "both tables freed after the drop")?;
    check(vm.live_handles() == 0, "no live handles")?;
    check(
        vm.memory_bytes() <= baseline.saturating_add(64),
        "memory back to baseline",
    )?;
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn a_collected_host_function_releases_its_closure_once() -> TestResult {
    let mut vm = Vm::new()?;
    let captured = Rc::new(Cell::new(0u32));
    let held = Rc::clone(&captured);
    let f = vm.create_host_function("counter", move |_| {
        held.set(held.get().saturating_add(1));
        Ok(0)
    })?;
    f.call::<(), ()>(&mut vm, ())?;
    check(captured.get() == 1, "the closure ran")?;
    check(
        Rc::strong_count(&captured) == 2,
        "the store holds the closure",
    )?;
    drop(f);
    let stats = vm.collect();
    check(stats.functions_freed >= 1, "the native was freed")?;
    check(Rc::strong_count(&captured) == 1, "the closure was released")?;
    // The slot is reused, and the released closure is not released again.
    let g = vm.create_host_function("again", |_| Ok(0))?;
    g.call::<(), ()>(&mut vm, ())?;
    drop(g);
    vm.collect();
    check(Rc::strong_count(&captured) == 1, "released once")?;
    check(vm.live_handles() == 0, "no live handles")
}

#[test]
fn a_userdata_destructor_runs_exactly_once() -> TestResult {
    let drops = Rc::new(Cell::new(0));
    let mut vm = Vm::new()?;
    let ud = vm.create_userdata(Tracked(Rc::clone(&drops)))?;
    vm.collect();
    check(drops.get() == 0, "alive while held")?;
    check(ud.is::<Tracked>(&vm)?, "type check")?;
    check(!ud.is::<u32>(&vm)?, "wrong type")?;
    drop(ud);
    let stats = vm.collect();
    check(stats.userdata_freed == 1, "freed by the collector")?;
    check(drops.get() == 1, "destructor ran")?;
    vm.collect();
    check(drops.get() == 1, "ran once")?;

    // Alive at VM drop: the VM's drop runs it, once.
    let _held = vm.create_userdata(Tracked(Rc::clone(&drops)))?;
    check(vm.accounting_drift() == 0, "no drift")?;
    drop(vm);
    check(drops.get() == 2, "destructor at VM drop")
}

#[test]
fn dropped_handles_free_their_roots_before_the_next_handle() -> TestResult {
    // `globals` makes a handle without passing a drain point: the roots of
    // the handles dropped before it are reused, not kept until a collection.
    let mut vm = Vm::new()?;
    let before = vm.roots.live();
    for _ in 0..1000 {
        drop(vm.globals()?);
    }
    check(
        vm.roots.live() <= before.saturating_add(1),
        "dropped handles' roots reused",
    )?;
    check(vm.live_handles() == 0, "no live handles")
}

/// A host function that drops `held`'s userdata handle, runs `collect` and
/// records the destructor count `drops` shows when `collect` returns.
fn collects_in_a_callback(vm: &mut Vm, collect: fn(&mut crate::HostCtx<'_>)) -> Result<u32, Error> {
    let drops = Rc::new(Cell::new(0));
    let held = Rc::new(std::cell::RefCell::new(Some(
        vm.create_userdata(Tracked(Rc::clone(&drops)))?,
    )));
    let seen = Rc::new(Cell::new(u32::MAX));
    let (inner_held, inner_drops, inner_seen) =
        (Rc::clone(&held), Rc::clone(&drops), Rc::clone(&seen));
    let f = vm.create_host_function("collects", move |ctx| {
        drop(inner_held.borrow_mut().take());
        collect(ctx);
        inner_seen.set(inner_drops.get());
        Ok(0)
    })?;
    // The collector starts the callback paused, so the step the callback
    // drives begins a cycle that finds the userdata unreachable.
    vm.collect();
    f.call::<(), ()>(vm, ())?;
    Ok(seen.get())
}

#[test]
fn a_callbacks_collect_runs_destructors_before_it_returns() -> TestResult {
    let mut vm = Vm::new()?;
    let seen = collects_in_a_callback(&mut vm, |ctx| {
        ctx.collect();
    })?;
    check(seen == 1, "the destructor ran inside collect")
}

#[test]
fn a_callbacks_finishing_gc_step_runs_destructors_before_it_returns() -> TestResult {
    let mut vm = Vm::new()?;
    let seen = collects_in_a_callback(&mut vm, |ctx| {
        for _ in 0..10_000 {
            if ctx.gc_step(1 << 20) {
                break;
            }
        }
    })?;
    check(seen == 1, "the destructor ran inside the finishing gc_step")
}

#[test]
fn set_global_collects_what_a_dropped_handle_let_go() -> TestResult {
    // set_global is a safepoint: the userdata's last handle was dropped, so
    // a cycle there frees it and its destructor runs. 1000 distinct
    // 256-byte strings churn past the budget's pressure point.
    let drops = Rc::new(Cell::new(0));
    let mut vm = Vm::with_limits(Limits {
        max_memory_bytes: Some(256 * 1024),
        ..Limits::default()
    })?;
    drop(vm.create_userdata_with_size(Tracked(Rc::clone(&drops)), 16 * 1024)?);
    for n in 0..1000u32 {
        vm.set_global(
            "s",
            crate::HostValue::String(format!("{n:0256}").into_bytes()),
        )?;
    }
    check(
        drops.get() == 1,
        "the dropped userdata was freed and its destructor ran",
    )
}

#[test]
fn userdata_borrows_conflict_with_errors_not_panics() -> TestResult {
    let mut vm = Vm::new()?;
    let ud = vm.create_userdata(5u32)?;
    let cell = ud.cell::<u32>(&vm)?;
    let guard = cell.borrow_mut();
    let shared = ud.borrow(&vm, |v: &u32| *v);
    check(shared.is_err(), "conflicting borrow is an error")?;
    drop(guard);
    ud.borrow_mut(&vm, |v: &mut u32| *v = 9)?;
    check(ud.get_copy::<u32>(&vm)? == 9, "write through")?;
    check(ud.cell::<f64>(&vm).is_err(), "wrong type is an error")
}

#[test]
fn userdata_memory_is_charged_and_credited() -> TestResult {
    let mut vm = Vm::new()?;
    vm.collect();
    let before = vm.memory_bytes();
    let ud = vm.create_userdata_with_size(Vec::<u8>::new(), 4096)?;
    check(vm.memory_bytes() >= before.saturating_add(4096), "charged")?;
    drop(ud);
    vm.collect();
    check(vm.memory_bytes() <= before.saturating_add(64), "credited")?;
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn tagged_userdata_get_the_tag_metatable() -> TestResult {
    let mut vm = Vm::new()?;
    let mt = vm.create_table()?;
    mt.raw_set(&mut vm, "__type", "Mat4")?;
    vm.set_tag_metatable(62, Some(&mt))?;
    let ud = vm.create_userdata_tagged([0f32; 16], 62)?;
    check(ud.tag(&vm)? == 62, "tag")?;
    let got = ud.metatable(&mut vm)?.ok_or_else(|| fail("metatable"))?;
    check(
        vm.raw_equal(&Value::Table(got), &Value::Table(mt))?,
        "the tag's metatable",
    )?;
    check(vm.create_userdata_tagged(0u8, 200).is_err(), "tag limit")
}

#[test]
fn typed_host_functions_convert_and_report_argument_errors() -> TestResult {
    let mut vm = Vm::new()?;
    let add = vm.create_function("add", |_, (a, b): (f64, f64)| Ok(a + b))?;
    let sum: f64 = add.call(&mut vm, (1.5, 2.0))?;
    check(sum == 3.5, "sum")?;
    let sum: f64 = add.call(&mut vm, ("4", 1.0))?;
    check(sum == 5.0, "numeric strings convert")?;
    let err = add.call::<_, f64>(&mut vm, (1.0, "x"));
    match err {
        Err(Error::Lua {
            kind: ErrorKind::Runtime,
            message,
        }) => check(
            String::from_utf8_lossy(&message)
                .ends_with("invalid argument #2 to 'add' (number expected, got string)"),
            "luaL_typeerror text",
        )?,
        other => return Err(fail(&format!("expected an argument error, got {other:?}"))),
    }
    let err = add.call::<_, f64>(&mut vm, (1.0,));
    match err {
        Err(e) => check(
            e.message()
                .ends_with("missing argument #2 to 'add' (number expected)"),
            "missing argument text",
        )?,
        Ok(_) => return Err(fail("a missing argument converted")),
    }
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn host_errors_come_back_as_errors_with_their_status() -> TestResult {
    let mut vm = Vm::new()?;
    let raw = vm.create_host_function("raw", |_| Err(HostError::raw("plain")))?;
    match raw.call::<_, ()>(&mut vm, ()) {
        Err(Error::Lua {
            kind: ErrorKind::Runtime,
            message,
        }) => check(message == b"plain", "raw text")?,
        other => return Err(fail(&format!("{other:?}"))),
    }
    let oom = vm.create_host_function("oom", |_| Err(HostError::memory()))?;
    match oom.call::<_, ()>(&mut vm, ()) {
        Err(e) => check(e.is_memory(), "memory status kept")?,
        Ok(()) => return Err(fail("no error")),
    }
    let thrower = vm.create_function("thrower", move |_, (): ()| -> Result<(), HostError> {
        Err(HostError::from_value(Value::Number(7.0)))
    })?;
    match thrower.call::<_, ()>(&mut vm, ()) {
        Err(Error::Lua { message, .. }) => check(message == b"7", "value error")?,
        other => return Err(fail(&format!("{other:?}"))),
    }
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn reentry_past_the_limit_is_an_error() -> TestResult {
    let mut vm = Vm::with_limits(Limits {
        max_reentry: 8,
        ..Limits::default()
    })?;
    let depth = Rc::new(Cell::new(0u32));
    let seen = Rc::clone(&depth);
    let recurse = vm.create_host_function("recurse", move |ctx| {
        seen.set(seen.get().saturating_add(1));
        let me: Function = ctx.get(1)?;
        me.call::<_, ()>(ctx, &me)?;
        Ok(0)
    })?;
    match recurse.call::<_, ()>(&mut vm, &recurse) {
        Err(e) => check(e.message().contains("C stack overflow"), "overflow text")?,
        Ok(()) => return Err(fail("unbounded recursion returned")),
    }
    check(depth.get() == 8, "stopped at max_reentry")?;
    // The VM is usable afterwards.
    let ok = vm.create_function("ok", |_, (): ()| Ok(1.0))?;
    check(ok.call::<_, f64>(&mut vm, ())? == 1.0, "usable")?;
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn a_host_callback_that_yields_where_it_cannot_gets_an_error() -> TestResult {
    let mut vm = Vm::new()?;
    let y = vm.create_host_function("y", |ctx| {
        ctx.push(1.0)?;
        ctx.yield_values(1)
    })?;
    match y.call::<_, ()>(&mut vm, ()) {
        Err(e) => check(
            e.message()
                .contains("attempt to yield across metamethod/C-call boundary"),
            "yield error text",
        )?,
        Ok(()) => return Err(fail("a yield from a host call returned")),
    }
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn a_thread_yields_from_a_host_function_and_continues() -> TestResult {
    let mut vm = Vm::new()?;
    // Yields `base + 1`, then on resume returns `base + resume value`.
    let body = vm.create_host_function_k(
        "body",
        |ctx| {
            let base = ctx.check_number(1)?;
            ctx.push(base + 1.0)?;
            ctx.yield_values(1)
        },
        |ctx, status| {
            if status != CallStatus::Ok {
                return Err(HostError::raw("unexpected status"));
            }
            let base = ctx.check_number(1)?;
            let resumed: f64 = ctx.get(-1)?;
            ctx.push(base + resumed)?;
            Ok(1)
        },
    )?;
    let co = vm.create_thread(&body)?;
    check(co.status(&vm)? == ThreadState::Resumable, "fresh")?;
    let first: f64 = co.resume(&mut vm, 10.0)?;
    check(first == 11.0, "yielded value")?;
    check(co.status(&vm)? == ThreadState::Resumable, "suspended")?;
    let second: f64 = co.resume(&mut vm, 5.0)?;
    check(second == 15.0, "continuation result")?;
    check(co.status(&vm)? == ThreadState::Finished, "finished")?;
    match co.resume::<_, ()>(&mut vm, ()) {
        Err(e) => check(e.message().contains("cannot resume dead coroutine"), "dead")?,
        Ok(()) => return Err(fail("resumed a dead thread")),
    }
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn a_failing_thread_reports_its_error_and_status() -> TestResult {
    let mut vm = Vm::new()?;
    let body = vm.create_host_function("body", |_| Err(HostError::raw("boom")))?;
    let co = vm.create_thread(&body)?;
    match co.resume::<_, ()>(&mut vm, ()) {
        Err(Error::Lua {
            kind: ErrorKind::Runtime,
            message,
        }) => check(message == b"boom", "message")?,
        other => return Err(fail(&format!("{other:?}"))),
    }
    check(co.status(&vm)? == ThreadState::Error, "error status")
}

#[test]
fn call_yieldable_runs_the_continuation_with_the_results() -> TestResult {
    let mut vm = Vm::new()?;
    let double = vm.create_function("double", |_, x: f64| Ok(x * 2.0))?;
    let outer = vm.create_host_function_k(
        "outer",
        |ctx| {
            ctx.push_copy(1)?;
            ctx.push_copy(2)?;
            ctx.call_yieldable(1, 1)
        },
        |ctx, status| {
            check_status(status, CallStatus::Ok)?;
            let r: f64 = ctx.get(-1)?;
            ctx.push(r + 1.0)?;
            Ok(1)
        },
    )?;
    let r: f64 = outer.call(&mut vm, (&double, 20.0))?;
    check(r == 41.0, "continuation saw the result")?;
    check(vm.accounting_drift() == 0, "no drift")
}

fn check_status(got: CallStatus, want: CallStatus) -> Result<(), HostError> {
    if got == want {
        Ok(())
    } else {
        Err(HostError::raw(format!("status {got:?}, expected {want:?}")))
    }
}

#[test]
fn pcall_yieldable_hands_the_error_to_the_continuation() -> TestResult {
    let mut vm = Vm::new()?;
    let fails = vm.create_host_function("fails", |_| Err(HostError::raw("bad")))?;
    let outer = vm.create_host_function_k(
        "outer",
        |ctx| {
            ctx.push(7.0)?; // state at index 2
            ctx.push_copy(1)?;
            ctx.pcall_yieldable(0, 1)
        },
        |ctx, status| {
            check_status(status, CallStatus::Error(ErrorKind::Runtime))?;
            let state: f64 = ctx.get(2)?;
            let message: String = ctx.get(-1)?;
            if ctx.top() != 3 {
                return Err(HostError::raw(format!("top {}", ctx.top())));
            }
            ctx.push(format!("{state}:{message}"))?;
            Ok(1)
        },
    )?;
    let r: String = outer.call(&mut vm, &fails)?;
    check(r == "7:bad", "state and error")?;
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn the_stack_api_matches_the_c_api() -> TestResult {
    let mut vm = Vm::new()?;
    let f = vm.create_host_function("f", |ctx| {
        // [1, 2, 3]
        ctx.push(4.0)?;
        ctx.insert(1)?; // [4, 1, 2, 3]
        ctx.remove(2)?; // [4, 2, 3]
        ctx.push(9.0)?;
        ctx.replace(3)?; // [4, 2, 9]
        ctx.set_top(4)?; // [4, 2, 9, nil]
        ctx.push_copy(-4)?; // [4, 2, 9, nil, 4]
        Ok(ctx.top())
    })?;
    let out: MultiValue = f.call(&mut vm, (1.0, 2.0, 3.0))?;
    let got: Vec<Option<f64>> = out.0.iter().map(Value::as_number).collect();
    check(
        got == [Some(4.0), Some(2.0), Some(9.0), None, Some(4.0)],
        &format!("stack {got:?}"),
    )
}

#[test]
fn tables_honor_metamethods_through_handles() -> TestResult {
    let mut vm = Vm::new()?;
    let t = vm.create_table()?;
    let mt = vm.create_table()?;
    let index = vm.create_function("index", |_, (_t, k): (Table, String)| Ok(format!("<{k}>")))?;
    mt.raw_set(&mut vm, "__index", &index)?;
    t.set_metatable(&mut vm, Some(&mt))?;
    let v: String = t.get(&mut vm, "abc")?;
    check(v == "<abc>", "__index ran")?;
    let raw: Value = t.raw_get(&mut vm, "abc")?;
    check(raw.is_nil(), "raw get skips it")?;
    t.raw_set(&mut vm, 1.0, "a")?;
    t.raw_push(&mut vm, "b")?;
    check(t.raw_len(&vm)? == 2, "border")?;
    let seq: Vec<String> = t.sequence_values(&mut vm)?;
    check(seq == ["a", "b"], "sequence")?;
    let pairs: Vec<(Value, Value)> = t.pairs(&mut vm)?;
    check(pairs.len() == 2, "pairs")?;
    t.set_readonly(&mut vm, true)?;
    check(t.raw_set(&mut vm, "z", 1.0).is_err(), "readonly refuses")?;
    check(t.is_readonly(&vm)?, "readonly")?;
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn handles_are_vm_scoped() -> TestResult {
    let mut a = Vm::new()?;
    let mut b = Vm::new()?;
    let t = a.create_table()?;
    match t.set(&mut b, "x", 1.0) {
        Err(Error::Host(m)) => check(m.contains("other than the one"), "wrong-VM text")?,
        other => return Err(fail(&format!("{other:?}"))),
    }
    check(
        a.state_identity() != b.state_identity(),
        "identities differ",
    )?;
    // A handle made on a coroutine stays valid on the main thread.
    let made = Rc::new(Cell::new(false));
    let flag = Rc::clone(&made);
    let maker = a.create_host_function("maker", move |ctx| {
        let t = ctx.create_table()?;
        t.raw_set(ctx, "from", "coroutine")?;
        ctx.set_named_registry_value("made", &t)?;
        flag.set(true);
        Ok(0)
    })?;
    let co = a.create_thread(&maker)?;
    co.resume::<_, ()>(&mut a, ())?;
    drop(co);
    a.collect();
    let t: Table = a.named_registry_value("made")?;
    let from: String = t.raw_get(&mut a, "from")?;
    check(
        made.get() && from == "coroutine",
        "read from the main thread",
    )
}

#[test]
fn registry_keys_and_app_data() -> TestResult {
    let mut vm = Vm::new()?;
    let t = vm.create_table()?;
    t.raw_set(&mut vm, 1.0, "kept")?;
    let key = vm.create_registry_value(&t)?;
    drop(t);
    vm.collect();
    let t: Table = vm.registry_value(&key)?;
    let v: String = t.raw_get(&mut vm, 1.0)?;
    check(v == "kept", "registry value survived")?;
    drop(t);
    vm.remove_registry_value(key)?;
    let stats = vm.collect();
    check(stats.tables_freed == 1, "freed after unref")?;

    check(vm.set_app_data(Cell::new(3u32)).is_none(), "first set")?;
    let data = vm.app_data::<Cell<u32>>().ok_or_else(|| fail("app data"))?;
    data.set(4);
    let again = vm.app_data::<Cell<u32>>().ok_or_else(|| fail("app data"))?;
    check(again.get() == 4, "shared")?;
    check(vm.remove_app_data::<Cell<u32>>().is_some(), "removed")?;
    check(vm.app_data::<Cell<u32>>().is_none(), "gone")
}

#[test]
fn the_memory_limit_is_an_error_with_no_drift() -> TestResult {
    let mut vm = Vm::new()?;
    vm.collect();
    let used = vm.memory_bytes();
    vm.set_memory_limit(Some(used.saturating_add(16 * 1024)));
    let holder = vm.create_table()?;
    let mut hit = None;
    for i in 0..100_000u32 {
        let t = match vm.create_table_with_capacity(16, 0) {
            Ok(t) => t,
            Err(e) => {
                hit = Some(e);
                break;
            }
        };
        if let Err(e) = holder.raw_set(&mut vm, f64::from(i) + 1.0, t) {
            hit = Some(e);
            break;
        }
    }
    let error = hit.ok_or_else(|| fail("the limit never hit"))?;
    check(error.is_memory(), "a memory error")?;
    check(error.message() == "not enough memory", "its text")?;
    check(vm.memory_exhausted(), "the flag is set")?;
    check(vm.accounting_drift() == 0, "no drift at the limit")?;
    drop(holder);
    vm.collect();
    check(vm.accounting_drift() == 0, "no drift after collection")?;
    vm.clear_memory_exhausted();
    check(!vm.memory_exhausted(), "cleared")?;
    check(vm.create_table().is_ok(), "allocates again")?;
    vm.set_memory_limit(None);
    Ok(())
}

#[test]
fn values_coerce_as_the_c_api_does() -> TestResult {
    let mut vm = Vm::new()?;
    let s = vm
        .coerce_string(&Value::Number(0.1))?
        .ok_or_else(|| fail("number to string"))?;
    check(s.to_str(&vm)? == "0.1", "%.14g")?;
    check(
        vm.coerce_string(&Value::Boolean(true))?.is_none(),
        "no bool",
    )?;
    let s = vm.create_string("12.5")?;
    check(
        vm.coerce_number(&Value::String(s))? == Some(12.5),
        "string to number",
    )?;
    let b = vm.create_buffer_from(b"abcd")?;
    check(vm.objlen(&Value::Buffer(b.clone()))? == 4, "buffer objlen")?;
    b.with_bytes_mut(&mut vm, |bytes| {
        if let Some(first) = bytes.first_mut() {
            *first = b'z';
        }
    })?;
    check(b.read_bytes(&vm, 0, 2)? == b"zb", "in place")?;
    check(b.read_bytes(&vm, 3, 2).is_err(), "out of bounds")?;
    let ud: AnyUserData = vm.create_userdata(1u8)?;
    check(
        vm.to_pointer(&Value::UserData(ud.clone()))? != 0,
        "identity",
    )?;
    let t = vm.create_table()?;
    let s = vm.tostring(&Value::Table(t))?.to_str(&vm)?;
    check(s.starts_with("table: "), "tostring")
}

/// Review round 1: a converted key must stay rooted while the value
/// converts. Converting a large string under a tight limit runs the
/// collector; an unrooted key string was swept and its slot reused.
#[test]
fn a_key_stays_rooted_while_its_value_converts() -> TestResult {
    let mut vm = Vm::new()?;
    let t = vm.create_table()?;
    let big = "v".repeat(110 * 1024);
    for i in 0..16 {
        vm.collect();
        vm.set_memory_limit(Some(vm.used_memory().saturating_add(200 * 1024)));
        let key = format!("rooted_key_{i}");
        t.raw_set(&mut vm, key.as_str(), big.as_str())?;
        t.set(&mut vm, format!("set_{key}").as_str(), big.as_str())?;
        let _other = vm.create_string(format!("unrelated_{i}"))?;
        let raw: Option<String> = t.raw_get(&mut vm, key.as_str())?;
        check(
            raw.map(|s| s.len()) == Some(big.len()),
            "raw_set key survives",
        )?;
        let via_set: Option<String> = t.raw_get(&mut vm, format!("set_{key}").as_str())?;
        check(
            via_set.map(|s| s.len()) == Some(big.len()),
            "set key survives",
        )?;
        t.raw_set(&mut vm, key.as_str(), Value::Nil)?;
        t.raw_set(&mut vm, format!("set_{key}").as_str(), Value::Nil)?;
        vm.set_memory_limit(None);
    }
    vm.collect();
    check(vm.accounting_drift() == 0, "no drift")
}

/// Review round 1: without a continuation, `call_yieldable`'s results are
/// the function's results even when the callee sat in an argument slot.
#[test]
fn call_yieldable_without_a_continuation_returns_the_call_results() -> TestResult {
    let mut vm = Vm::new()?;
    let double = vm.create_function("double", |_, x: f64| Ok(x * 2.0))?;
    let relay = vm.create_host_function("relay", |ctx| ctx.call_yieldable(1, -1))?;
    let got: f64 = relay.call(&mut vm, (double.clone(), 21.0))?;
    check(got == 42.0, "relay returns the callee's result")?;
    let relay_pcall = vm.create_host_function("relay_pcall", |ctx| ctx.pcall_yieldable(1, -1))?;
    let got: (f64, Value) = relay_pcall.call(&mut vm, (double, 4.0))?;
    check(
        got.0 == 8.0 && got.1.is_nil(),
        "pcall relay returns one result",
    )?;
    let fails = vm.create_host_function("fails", |_| Err(HostError::raw("boom")))?;
    let got: String = relay_pcall.call(&mut vm, (fails, 0.0))?;
    check(
        got == "boom",
        "a failed protected call returns the error value",
    )
}

/// Review round 1: native integers convert exactly; out-of-range numbers
/// are errors, including the bound `MAX as f64` rounds up to.
#[test]
fn integer_conversions_are_exact_and_range_checked() -> TestResult {
    use crate::FromLua;
    let mut vm = Vm::new()?;
    let exact = i64::from_lua(Value::Integer(9_007_199_254_740_993), &mut vm)?;
    check(
        exact == 9_007_199_254_740_993,
        "i64 from an integer is exact",
    )?;
    check(
        u8::from_lua(Value::Integer(256), &mut vm).is_err(),
        "u8 from integer 256 fails",
    )?;
    check(
        i64::from_lua(Value::Number(2f64.powi(63)), &mut vm).is_err(),
        "i64 from 2^63 fails",
    )?;
    check(
        i64::from_lua(Value::Number(-(2f64.powi(63))), &mut vm)? == i64::MIN,
        "i64 from -2^63 is MIN",
    )?;
    check(
        u64::from_lua(Value::Number(2f64.powi(64)), &mut vm).is_err(),
        "u64 from 2^64 fails",
    )?;
    check(
        u8::from_lua(Value::Number(255.9), &mut vm)? == 255,
        "u8 truncates",
    )?;
    check(
        u8::from_lua(Value::Number(-0.5), &mut vm)? == 0,
        "-0.5 truncates to 0",
    )?;
    check(
        u8::from_lua(Value::Number(-1.0), &mut vm).is_err(),
        "u8 from -1 fails",
    )?;
    check(
        i32::from_lua(Value::Number(f64::NAN), &mut vm).is_err(),
        "NaN fails",
    )
}

/// Review round 2: `pairs` roots its whole snapshot before converting, so
/// a collection during a conversion cannot free a weak table's values.
#[test]
fn pairs_roots_its_snapshot_before_converting() -> TestResult {
    #[derive(Clone, Copy)]
    struct Slot(u32);
    let mut vm = Vm::new()?;
    let t = vm.create_table()?;
    let mt = vm.create_table()?;
    mt.raw_set(&mut vm, "__mode", "v")?;
    t.set_metatable(&mut vm, Some(&mt))?;
    for round in 0..8u32 {
        // Fresh values only the weak table holds: still in it when `pairs`
        // takes its snapshot, collectable from then on.
        for i in 0..400u32 {
            let ud = vm.create_userdata(Slot(i))?;
            t.raw_set(&mut vm, f64::from(i) + 0.5, &ud)?;
        }
        // Each numeric key converts to a new string: allocation enough to
        // run collection steps mid-loop under a tight limit.
        vm.set_memory_limit(Some(vm.used_memory().saturating_add(32 * 1024)));
        let got: Vec<(String, AnyUserData)> = t.pairs(&mut vm)?;
        vm.set_memory_limit(None);
        check(got.len() == 400, &format!("round {round}: every entry"))?;
        for (k, ud) in &got {
            let i = ud.get_copy::<Slot>(&vm)?.0;
            check(*k == format!("{i}.5"), "each value matches its key")?;
        }
        drop(got);
        vm.collect();
    }
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn userdata_payloads_are_reachable_erased() -> TestResult {
    let mut vm = Vm::new()?;
    let ud = vm.create_userdata(7u32)?;
    let payload = ud.payload(&vm)?;
    let cell = payload
        .downcast_ref::<std::cell::RefCell<u32>>()
        .ok_or_else(|| fail("payload is the cell"))?;
    check(*cell.borrow() == 7, "same value")?;
    *cell.borrow_mut() = 8;
    check(ud.get_copy::<u32>(&vm)? == 8, "same cell")
}

#[test]
fn host_built_userdata_dispatchers_route_fields_and_methods() -> TestResult {
    let mut vm = Vm::new()?;
    let getters = vm.create_table()?;
    let setters = vm.create_table()?;
    let methods = vm.create_table()?;
    let get_x = vm.create_function("x", |ctx, ud: AnyUserData| {
        ud.get_copy::<u32>(ctx).map_err(HostError::from)
    })?;
    getters.raw_set(&mut vm, "x", get_x)?;
    let constant = vm_function_returning(&mut vm, 11.0)?;
    getters.raw_set(&mut vm, 1, constant)?;
    let set_x = vm.create_function("x", |ctx, (ud, v): (AnyUserData, u32)| {
        ud.set_copy::<u32>(ctx, v).map_err(HostError::from)
    })?;
    setters.raw_set(&mut vm, "x", set_x)?;
    methods.raw_set(&mut vm, "name", "method")?;
    let (index, newindex) = vm.userdata_dispatchers(&getters, &setters, &methods)?;
    let ud = vm.create_userdata(3u32)?;

    let x: u32 = index.call(&mut vm, (&ud, "x"))?;
    check(x == 3, "getter")?;
    let one: f64 = index.call(&mut vm, (&ud, 1))?;
    check(one == 11.0, "a numeric key reaches its getter")?;
    let name: String = index.call(&mut vm, (&ud, "name"))?;
    check(name == "method", "method table")?;
    let missing: Value = index.call(&mut vm, (&ud, "nope"))?;
    check(missing.is_nil(), "unknown key reads nil")?;

    newindex.call::<_, ()>(&mut vm, (&ud, "x", 9))?;
    check(ud.get_copy::<u32>(&vm)? == 9, "setter")?;
    match newindex.call::<_, ()>(&mut vm, (&ud, "y", 1)) {
        Err(e) => check(
            e.message() == "attempt to set unknown field 'y' on userdata",
            "unknown field text",
        ),
        Ok(()) => Err(fail("an unknown field must not be set")),
    }
}

fn vm_function_returning(vm: &mut Vm, n: f64) -> Result<Function, Error> {
    vm.create_function("constant", move |_, _: MultiValue| Ok(n))
}

#[test]
fn thread_stack_values_read_as_cpp_leaves_them() -> TestResult {
    let mut vm = Vm::new()?;
    let body = vm.create_function("body", |_, _: MultiValue| -> Result<(), HostError> {
        Err(HostError::raw("boom"))
    })?;
    let thread = vm.create_thread(&body)?;
    let top = thread.stack_value(&mut vm, -1)?;
    check(
        matches!(&top, Value::Function(f) if vm.raw_equal(&Value::Function(f.clone()), &Value::Function(body.clone())).unwrap_or(false)),
        "a fresh thread holds its function",
    )?;
    check(
        thread.stack_value(&mut vm, 5)?.is_nil(),
        "outside the stack is nil",
    )?;
    check(thread.stack_value(&mut vm, 0)?.is_nil(), "index 0 is nil")?;
    check(
        thread.resume::<_, ()>(&mut vm, ()).is_err(),
        "the body fails",
    )?;
    check(
        thread.status(&vm)? == ThreadState::Error,
        "dead with an error",
    )?;
    for index in [-1, 1] {
        match thread.stack_value(&mut vm, index)? {
            Value::String(s) => check(s.as_bytes(&vm)? == b"boom", "the error is all there is")?,
            other => {
                return Err(fail(&format!(
                    "expected the error string, got {}",
                    other.type_name()
                )));
            }
        }
    }
    check(
        thread.stack_value(&mut vm, 2)?.is_nil(),
        "nothing above the error",
    )
}

/// `resume` takes what a thread yields or returns, so a parked thread's
/// API stack is empty then, never the execution stack below it.
#[test]
fn a_thread_that_yielded_or_returned_holds_nothing() -> TestResult {
    let mut vm = Vm::new()?;
    let body = vm.create_host_function_k(
        "body",
        |ctx| {
            ctx.push(7.0)?;
            ctx.yield_values(1)
        },
        |ctx, _| {
            ctx.push(8.0)?;
            Ok(1)
        },
    )?;
    let co = vm.create_thread(&body)?;
    let yielded: f64 = co.resume(&mut vm, ())?;
    check(yielded == 7.0, "yielded")?;
    for index in [-1, 1, 2] {
        check(
            co.stack_value(&mut vm, index)?.is_nil(),
            "a yielded thread holds nothing",
        )?;
    }
    let returned: f64 = co.resume(&mut vm, ())?;
    check(returned == 8.0, "returned")?;
    for index in [-1, 1] {
        check(
            co.stack_value(&mut vm, index)?.is_nil(),
            "a finished thread holds nothing",
        )?;
    }
    check(vm.accounting_drift() == 0, "no drift")
}

fn raise_table(vm: &mut Vm, tag: f64) -> Result<Function, Error> {
    let object = vm.create_table()?;
    object.raw_set(vm, "tag", tag)?;
    vm.create_function("raise", move |_, (): ()| -> Result<(), HostError> {
        Err(HostError::from_value(Value::Table(object.clone())))
    })
}

fn taken_tag(vm: &mut Vm) -> Result<f64, Error> {
    match vm.take_error_object() {
        Some(Value::Table(t)) => t.raw_get(vm, "tag"),
        other => Err(fail(&format!("no table error object: {other:?}"))),
    }
}

#[test]
fn a_non_string_error_object_is_kept_until_taken() -> TestResult {
    let mut vm = Vm::new()?;
    let raise = raise_table(&mut vm, 1.0)?;
    match raise.call::<_, ()>(&mut vm, ()) {
        Err(Error::Lua { message, .. }) => {
            check(message == b"(error object is a table value)", "rendered")?
        }
        other => return Err(fail(&format!("{other:?}"))),
    }
    check(taken_tag(&mut vm)? == 1.0, "the raised table")?;
    check(vm.take_error_object().is_none(), "taken once")?;

    // A thread's failure keeps its object too.
    let raise = raise_table(&mut vm, 2.0)?;
    let thread = vm.create_thread(&raise)?;
    check(thread.resume::<_, ()>(&mut vm, ()).is_err(), "thread fails")?;
    check(taken_tag(&mut vm)? == 2.0, "the thread's table")?;

    // A string error is its own text: nothing is kept.
    let plain = vm.create_host_function("plain", |_| Err(HostError::raw("plain")))?;
    check(plain.call::<_, ()>(&mut vm, ()).is_err(), "plain fails")?;
    check(vm.take_error_object().is_none(), "nothing kept for text")?;
    check(vm.accounting_drift() == 0, "no drift")
}

/// The kept object belongs to the latest failure: a later string error
/// clears one that was never taken, on calls and on threads alike.
#[test]
fn a_kept_error_object_belongs_to_the_latest_failure() -> TestResult {
    let mut vm = Vm::new()?;
    let raise = raise_table(&mut vm, 1.0)?;
    let plain = vm.create_host_function("plain", |_| Err(HostError::raw("plain")))?;

    check(raise.call::<_, ()>(&mut vm, ()).is_err(), "raise fails")?;
    check(plain.call::<_, ()>(&mut vm, ()).is_err(), "plain fails")?;
    check(
        vm.take_error_object().is_none(),
        "the string error cleared it",
    )?;

    check(
        raise.call::<_, ()>(&mut vm, ()).is_err(),
        "raise fails again",
    )?;
    let thread = vm.create_thread(&plain)?;
    check(
        thread.resume::<_, ()>(&mut vm, ()).is_err(),
        "the thread fails",
    )?;
    check(
        vm.take_error_object().is_none(),
        "the thread's string error cleared it",
    )?;
    check(vm.accounting_drift() == 0, "no drift")
}

// ---- loans --------------------------------------------------------------

/// A loan for the tests: borrowed, non-`'static` state a host function
/// writes to.
trait Probe {
    fn hit(&mut self, tag: &str);
    fn log(&mut self) -> &mut Vec<String>;
}

enum Probes {}

impl crate::LoanFamily for Probes {
    type Loan<'l> = dyn Probe + 'l;

    fn shorten<'a, 'l: 'a>(loan: &'a mut (dyn Probe + 'l)) -> &'a mut (dyn Probe + 'a) {
        loan
    }
}

struct Log<'a> {
    prefix: &'static str,
    out: &'a mut Vec<String>,
}

impl Probe for Log<'_> {
    fn hit(&mut self, tag: &str) {
        self.out.push(format!("{}{tag}", self.prefix));
    }

    fn log(&mut self) -> &mut Vec<String> {
        self.out
    }
}

fn hit(ctx: &mut crate::HostCtx<'_, Probes>, tag: &str) -> Result<(), HostError> {
    match ctx.loan() {
        Some(loan) => {
            loan.hit(tag);
            Ok(())
        }
        None => Err(HostError::raw("no loan")),
    }
}

#[test]
fn a_loan_reaches_every_host_function_its_call_reaches() -> TestResult {
    let mut vm: Vm<Probes> = Vm::lending(Limits::default())?;
    let leaf = vm.create_host_function("leaf", |ctx| hit(ctx, "leaf").map(|()| 0))?;
    let index = vm.create_host_function("index", |ctx| {
        hit(ctx, "index")?;
        ctx.push(1.0)?;
        Ok(1)
    })?;
    let t = vm.create_table()?;
    let mt = vm.create_table()?;
    mt.set(&mut vm, "__index", &index)?;
    t.set_metatable(&mut vm, Some(&mt))?;
    let pcall: Function = vm.globals()?.get(&mut vm, "pcall")?;
    let inner = leaf.clone();
    let outer = vm.create_host_function("outer", move |ctx| {
        hit(ctx, "outer")?;
        // A call from the host function, then a protected one.
        ctx.push(Value::Function(inner.clone()))?;
        ctx.call_top(0, 0)?;
        ctx.push(Value::Function(inner.clone()))?;
        ctx.pcall_top(0, 0)?;
        // A metamethod the host function runs.
        ctx.push(Value::Table(t.clone()))?;
        ctx.push_field(-1, b"x")?;
        ctx.pop(2)?;
        // The base library's pcall: the leaf runs from the frame loop.
        ctx.push(Value::Function(pcall.clone()))?;
        ctx.push(Value::Function(inner.clone()))?;
        ctx.call_top(1, 0)?;
        // A child loan reborrowed from this one, lent to a call of its own.
        let (vm, loan) = ctx.vm_and_loan();
        let Some(parent) = loan else {
            return Err(HostError::raw("no loan"));
        };
        let mut child = Log {
            prefix: "child:",
            out: parent.log(),
        };
        inner.call_lent::<_, (), _>(vm, &mut child, ())?;
        parent.hit("outer-after");
        Ok(0)
    })?;
    let mut out = Vec::new();
    let mut log = Log {
        prefix: "",
        out: &mut out,
    };
    outer.call_lent::<_, (), _>(&mut vm, &mut log, ())?;
    let expected = [
        "outer",
        "leaf",
        "leaf",
        "index",
        "leaf",
        "child:leaf",
        "outer-after",
    ];
    check(
        out == expected,
        "every host function saw the loan, in order",
    )?;
    // Without a loan the same function sees none.
    check(
        leaf.call::<_, ()>(&mut vm, ()).is_err(),
        "no loan without call_lent",
    )?;
    check(vm.live_handles() > 0, "handles still held")
}

#[test]
fn a_loan_ends_with_its_call() -> TestResult {
    let mut vm: Vm<Probes> = Vm::lending(Limits::default())?;
    let seen = Rc::new(Cell::new(0u32));
    let counter = Rc::clone(&seen);
    let probe = vm.create_host_function("probe", move |ctx| {
        if ctx.loan().is_some() {
            counter.set(counter.get().saturating_add(1));
        }
        Ok(0)
    })?;
    let mut out = Vec::new();
    let mut log = Log {
        prefix: "",
        out: &mut out,
    };
    probe.call_lent::<_, (), _>(&mut vm, &mut log, ())?;
    probe.call::<_, ()>(&mut vm, ())?;
    check(seen.get() == 1, "only the lent call saw the loan")
}

#[test]
fn sandbox_traverses_already_readonly_tables_and_metatables() -> TestResult {
    let mut vm = Vm::new()?;
    let globals = vm.globals()?;
    let nested = vm.create_table()?;
    let nested_meta = vm.create_table()?;
    let key_table = vm.create_table()?;
    let key_table_meta = vm.create_table()?;
    key_table.set_metatable(&mut vm, Some(&key_table_meta))?;
    nested.set(&mut vm, &key_table, 1.0)?;
    nested.set_metatable(&mut vm, Some(&nested_meta))?;
    nested.set_readonly(&mut vm, true)?;
    globals.set(&mut vm, "FrozenWrapper", &nested)?;
    globals.set_readonly(&mut vm, true)?;

    vm.sandbox()?;
    check(
        nested_meta.is_readonly(&vm)?,
        "metatable of already-readonly table must be frozen by sandbox()",
    )?;
    check(
        key_table.is_readonly(&vm)? && key_table_meta.is_readonly(&vm)?,
        "table-valued keys and their metatables must be frozen by sandbox()",
    )?;
    let math: Table = globals.get(&mut vm, "math")?;
    check(
        math.is_readonly(&vm)?,
        "nested library table under pre-frozen globals must be frozen by sandbox()",
    )
}

#[test]
fn sparse_table_len_after_clearing_first_element_finds_border() -> TestResult {
    let mut vm = Vm::new()?;
    // Case 1: reading `#t` before writing a sparse element `t[5]` must not pin `#t` to 1.
    let t1 = vm.create_table_with_capacity(8, 0)?;
    t1.raw_set(&mut vm, 1i64, 10.0)?;
    check(t1.raw_len(&vm)? == 1, "initial border should be 1")?;
    t1.raw_set(&mut vm, 5i64, 50.0)?;
    check(
        t1.raw_len(&vm)? == 5,
        "writing sparse t[5] after reading #t must match uncached border 5",
    )?;

    // Case 2: clearing `t[1]` and writing `t[5]` must also find border 5.
    let t2 = vm.create_table_with_capacity(8, 0)?;
    t2.raw_set(&mut vm, 1i64, 10.0)?;
    check(t2.raw_len(&vm)? == 1, "initial border should be 1")?;
    t2.raw_set(&mut vm, 1i64, Value::Nil)?;
    t2.raw_set(&mut vm, 5i64, 50.0)?;
    check(
        t2.raw_len(&vm)? == 5,
        "clearing t[1] and setting t[5] in a preallocated table must find border 5",
    )
}

#[test]
fn backward_jump_opcode_triggers_interrupt_safepoint() -> TestResult {
    // Raw Luau v3 bytecode containing a backward `OP_JUMP -1` self-loop (not `OP_JUMPBACK`).
    let mut chunk = vec![
        3u8, // version 3
        0,   // string_count = 0
        1,   // proto_count = 1
        1,   // maxstacksize = 1
        0,   // numparams = 0
        0,   // nups = 0
        0,   // is_vararg = 0
        2,   // sizecode = 2
    ];
    // insn 0: OP_JUMP (23), D = -1 -> loops to pc 0
    let jump_self: u32 = u32::from(crate::bytecode::op::JUMP) | (u32::from((-1i16) as u16) << 16);
    // insn 1: OP_RETURN (22), A = 0, B = 1 (0 results)
    let ret0: u32 = u32::from(crate::bytecode::op::RETURN) | (1u32 << 16);
    chunk.extend_from_slice(&jump_self.to_le_bytes());
    chunk.extend_from_slice(&ret0.to_le_bytes());
    chunk.extend_from_slice(&[
        0, // sizek = 0
        0, // sizep = 0
        0, // linedefined = 0
        0, // debugname = 0
        0, // has_lineinfo = 0
        0, // has_debuginfo = 0
        0, // mainid = 0
    ]);

    let mut vm = Vm::new()?;
    let steps = Rc::new(Cell::new(0u32));
    let steps_hook = Rc::clone(&steps);
    vm.set_interrupt(move || {
        let next = steps_hook.get().saturating_add(1);
        steps_hook.set(next);
        if next >= 5 {
            Err(HostError::new("backward jump interrupted"))
        } else {
            Ok(())
        }
    });
    let func = vm.load(b"jump_self", &chunk)?;
    let err = func.call::<(), ()>(&mut vm, ());
    check(
        err.is_err(),
        "crafted backward OP_JUMP must be terminated by interrupt hook",
    )?;
    check(
        steps.get() == 5,
        "interrupt hook must fire on each backward OP_JUMP iteration",
    )
}

#[test]
fn forgloop_reserved_aux_bits_are_rejected() -> TestResult {
    // Raw Luau v3 bytecode containing `FORGLOOP` with reserved aux bits (`0x0000_0102`).
    let mut chunk = vec![
        3u8, // version 3
        0,   // string_count = 0
        1,   // proto_count = 1
        8,   // maxstacksize = 8
        0,   // numparams = 0
        0,   // nups = 0
        0,   // is_vararg = 0
        3,   // sizecode = 3
    ];
    let forgloop: u32 =
        u32::from(crate::bytecode::op::FORGLOOP) | (u32::from((-1i16) as u16) << 16);
    let aux_reserved: u32 = 0x0000_0102;
    let ret0: u32 = u32::from(crate::bytecode::op::RETURN) | (1u32 << 16);
    chunk.extend_from_slice(&forgloop.to_le_bytes());
    chunk.extend_from_slice(&aux_reserved.to_le_bytes());
    chunk.extend_from_slice(&ret0.to_le_bytes());
    chunk.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0]);

    check(
        crate::validate_bytecode(&chunk).is_err(),
        "validate_bytecode must reject FORGLOOP reserved aux bits",
    )?;
    let mut vm = Vm::new()?;
    check(
        vm.load(b"forgloop_reserved", &chunk).is_err(),
        "vm.load verifier must reject FORGLOOP reserved aux bits",
    )
}

fn build_pure_closure_chunk_with_child_code(
    child_maxstacksize: u8,
    child_code: &[u32],
) -> Vec<u8> {
    use crate::bytecode::{op, tag};
    // v3 bytecode with 2 protos:
    // - proto 0: child closure (`child_code`)
    // - proto 1 (main): `DUPCLOSURE R0 K0; RETURN R0 2` where K0 = Closure(proto 0)
    let mut chunk = vec![
        3u8, // version 3
        0,   // string_count = 0
        2,   // proto_count = 2
        // --- proto 0 (child) ---
        child_maxstacksize,
        0, // numparams
        0, // nups
        0, // is_vararg
        child_code.len() as u8,
    ];
    for &word in child_code {
        chunk.extend_from_slice(&word.to_le_bytes());
    }
    chunk.extend_from_slice(&[
        0, // sizek
        0, // sizep
        0, // linedefined
        0, // debugname
        0, // lineinfo
        0, // debuginfo
        // --- proto 1 (main) ---
        2, // maxstacksize
        0, // numparams
        0, // nups
        0, // is_vararg
        2, // sizecode
    ]);
    let dupclosure: u32 = u32::from(op::DUPCLOSURE); // A=0, D=0
    let ret1: u32 = u32::from(op::RETURN) | (2u32 << 16); // A=0, B=2 (return 1 value)
    chunk.extend_from_slice(&dupclosure.to_le_bytes());
    chunk.extend_from_slice(&ret1.to_le_bytes());
    chunk.extend_from_slice(&[
        1, // sizek = 1
        tag::CONSTANT_CLOSURE,
        0, // fid = 0
        0, // sizep
        0, // linedefined
        0, // debugname
        0, // lineinfo
        0, // debuginfo
        1, // main_id = 1
    ]);
    chunk
}

#[test]
fn validate_bytecode_summary_matches_loader_verifier_on_child_protos() -> TestResult {
    use crate::bytecode::{op, tag};

    // Valid baseline pure-closure chunk passes both standalone validator and vm.load.
    let ret0: u32 = u32::from(op::RETURN) | (1u32 << 16);
    let valid = build_pure_closure_chunk_with_child_code(2, &[ret0]);
    let summary =
        crate::validate_bytecode_summary(&valid).map_err(|e| Error::Host(e.to_string()))?;
    check(
        summary.main_returns_pure_closure,
        "valid pure closure chunk must report main_returns_pure_closure",
    )?;
    let mut vm = Vm::new()?;
    let _ = vm.load(b"valid_pure", &valid)?;

    // 1. Out-of-range register inside child proto (`MOVE R0, R9` with maxstacksize=2).
    let bad_reg: u32 = u32::from(op::MOVE) | (9u32 << 16);
    let bad_reg_chunk = build_pure_closure_chunk_with_child_code(2, &[bad_reg, ret0]);
    check(
        crate::validate_bytecode_summary(&bad_reg_chunk).is_err(),
        "validate_bytecode_summary must reject out-of-range register in child proto",
    )?;
    check(
        vm.load(b"bad_reg", &bad_reg_chunk).is_err(),
        "vm.load must also reject out-of-range register in child proto",
    )?;

    // 2. Jump landing on an AUX word (`JUMP +2` jumping into LOADKX's AUX word at pc 2).
    let jump_to_aux: u32 = u32::from(op::JUMP) | (1u32 << 16); // next=1, target=1+1=2 (AUX of LOADKX at pc 1)
    let loadkx: u32 = u32::from(op::LOADKX);
    let aux_zero: u32 = 0;
    let bad_jump_chunk =
        build_pure_closure_chunk_with_child_code(2, &[jump_to_aux, loadkx, aux_zero, ret0]);
    check(
        crate::validate_bytecode_summary(&bad_jump_chunk).is_err(),
        "validate_bytecode_summary must reject jump landing on AUX word in child proto",
    )?;
    check(
        vm.load(b"bad_jump", &bad_jump_chunk).is_err(),
        "vm.load must also reject jump landing on AUX word",
    )?;

    // 3. NAMECALL not followed by CALL/CALLFB.
    let mut bad_namecall_chunk = vec![
        3u8, // version 3
        1,   // string_count = 1
        1, b'f', // string 1 = "f"
        1,   // proto_count = 1
        4,   // maxstacksize
        0, 0, 0,
        3, // sizecode
    ];
    let namecall: u32 = u32::from(op::NAMECALL); // A=0, B=0, aux=0 (string k0)
    bad_namecall_chunk.extend_from_slice(&namecall.to_le_bytes());
    bad_namecall_chunk.extend_from_slice(&0u32.to_le_bytes()); // aux = k0
    bad_namecall_chunk.extend_from_slice(&ret0.to_le_bytes()); // RETURN instead of CALL!
    bad_namecall_chunk.extend_from_slice(&[
        1,
        tag::CONSTANT_STRING,
        1, // string id 1
        0, 0, 0, 0, 0, 0,
    ]);
    check(
        crate::validate_bytecode_summary(&bad_namecall_chunk).is_err(),
        "validate_bytecode_summary must reject NAMECALL not followed by CALL",
    )?;
    check(
        vm.load(b"bad_namecall", &bad_namecall_chunk).is_err(),
        "vm.load must also reject NAMECALL not followed by CALL",
    )?;

    // 4. Nil table template key rejected by both validator and loader.
    let mut bad_table_key = vec![
        3u8, 0, 1, // v3, 0 strings, 1 proto
        2, 0, 0, 0,
        1, // sizecode
    ];
    bad_table_key.extend_from_slice(&ret0.to_le_bytes());
    bad_table_key.extend_from_slice(&[
        2, // sizek = 2
        tag::CONSTANT_NIL,
        tag::CONSTANT_TABLE,
        1, // 1 key
        0, // key = k0 (NIL!)
        0, 0, 0, 0, 0, 0,
    ]);
    check(
        crate::validate_bytecode_summary(&bad_table_key).is_err(),
        "validate_bytecode_summary must reject nil table template key",
    )?;
    check(
        vm.load(b"bad_table_key", &bad_table_key).is_err(),
        "vm.load must also reject nil table template key",
    )?;

    // 5. NaN vector constant as table template key rejected by both validator and loader.
    let mut bad_vec_table_key = vec![
        3u8, 0, 1, // v3, 0 strings, 1 proto
        2, 0, 0, 0,
        1, // sizecode
    ];
    bad_vec_table_key.extend_from_slice(&ret0.to_le_bytes());
    bad_vec_table_key.push(2); // sizek = 2
    bad_vec_table_key.push(tag::CONSTANT_VECTOR);
    bad_vec_table_key.extend_from_slice(&f32::NAN.to_le_bytes());
    bad_vec_table_key.extend_from_slice(&0.0f32.to_le_bytes());
    bad_vec_table_key.extend_from_slice(&0.0f32.to_le_bytes());
    bad_vec_table_key.extend_from_slice(&0.0f32.to_le_bytes());
    bad_vec_table_key.extend_from_slice(&[
        tag::CONSTANT_TABLE,
        1, // 1 key
        0, // key = k0 (Vector with NaN!)
        0, 0, 0, 0, 0, 0,
    ]);
    check(
        crate::validate_bytecode_summary(&bad_vec_table_key).is_err(),
        "validate_bytecode_summary must reject NaN vector table template key",
    )?;
    check(
        vm.load(b"bad_vec_table_key", &bad_vec_table_key).is_err(),
        "vm.load must also reject NaN vector table template key",
    )?;

    // 6. Import constant used as table template key sets `has_import_table_keys`
    //    so callers conservatively verify against the bounded VM environment.
    let mut import_table_key = vec![
        3u8, 1, // v3, 1 string
        3, b'f', b'o', b'o', // string 1 = "foo"
        1, // 1 proto
        2, 0, 0, 0,
        1, // sizecode
    ];
    import_table_key.extend_from_slice(&ret0.to_le_bytes());
    import_table_key.push(3); // sizek = 3
    import_table_key.extend_from_slice(&[tag::CONSTANT_STRING, 1]); // k0 = "foo"
    import_table_key.push(tag::CONSTANT_IMPORT);
    let import_id: u32 = 1u32 << 30; // 1 segment, key = k0
    import_table_key.extend_from_slice(&import_id.to_le_bytes()); // k1 = import("foo")
    import_table_key.extend_from_slice(&[
        tag::CONSTANT_TABLE,
        1, // 1 key
        1, // key = k1 (CONSTANT_IMPORT)
        0, 0, 0, 0, 0, 0,
    ]);
    let import_summary = crate::validate_bytecode_summary(&import_table_key)
        .map_err(|e| Error::Host(e.to_string()))?;
    check(
        import_summary.has_env_dependent_constants,
        "import constant table template key must set has_env_dependent_constants",
    )?;
    check(
        vm.load(b"import_table_key", &import_table_key).is_err(),
        "vm.load must reject unresolved nil import constant as table template key",
    )?;

    // 7. `ADDK` backed by `CONSTANT_IMPORT(math.pi)` must pass structural
    //    validation with `has_env_dependent_constants = true` and run cleanly in Vm.
    let mut addk_import_chunk = vec![
        3u8, 2, // v3, 2 strings
        4, b'm', b'a', b't', b'h', // string 1 = "math"
        2, b'p', b'i', // string 2 = "pi"
        1, // 1 proto
        2, 0, 0, 0,
        3, // sizecode: LOADN R0 1; ADDK R0 R0 K2; RETURN R0 2
    ];
    let loadn_r0_1: u32 = u32::from(op::LOADN) | (1u32 << 16);
    let addk_r0_r0_k2: u32 = u32::from(op::ADDK) | (2u32 << 24);
    let ret1: u32 = u32::from(op::RETURN) | (2u32 << 16);
    addk_import_chunk.extend_from_slice(&loadn_r0_1.to_le_bytes());
    addk_import_chunk.extend_from_slice(&addk_r0_r0_k2.to_le_bytes());
    addk_import_chunk.extend_from_slice(&ret1.to_le_bytes());
    addk_import_chunk.push(3); // sizek = 3
    addk_import_chunk.extend_from_slice(&[tag::CONSTANT_STRING, 1]); // k0 = "math"
    addk_import_chunk.extend_from_slice(&[tag::CONSTANT_STRING, 2]); // k1 = "pi"
    addk_import_chunk.push(tag::CONSTANT_IMPORT);
    let math_pi_import: u32 = (2u32 << 30) | (1u32 << 10); // count=2, ids=[k0, k1]
    addk_import_chunk.extend_from_slice(&math_pi_import.to_le_bytes());
    addk_import_chunk.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    let addk_summary = crate::validate_bytecode_summary(&addk_import_chunk)
        .map_err(|e| Error::Host(e.to_string()))?;
    check(
        addk_summary.has_env_dependent_constants,
        "ADDK over CONSTANT_IMPORT must mark has_env_dependent_constants",
    )?;
    let mut sandboxed = Vm::new()?;
    sandboxed.sandbox()?;
    let addk_fn = sandboxed.load(b"addk_math_pi", &addk_import_chunk)?;
    let sum: f64 = addk_fn.call(&mut sandboxed, ())?;
    check(
        (sum - (1.0 + std::f64::consts::PI)).abs() < 1e-9,
        "ADDK over CONSTANT_IMPORT(math.pi) must execute cleanly in sandboxed Vm",
    )?;

    // 8. Scratch memory budget enforcement rejects chunks exceeding the configured scratch limit.
    check(
        crate::bytecode::validate::validate_bytecode_summary_with_scratch_limit(&valid, 4).is_err(),
        "validator must reject chunk when scratch allocations exceed budget",
    )?;
    let under_budget =
        crate::bytecode::validate::validate_bytecode_summary_with_scratch_limit(&valid, 1024)
            .map_err(|e| Error::Host(e.to_string()))?;
    check(
        under_budget.main_returns_pure_closure && under_budget.estimated_load_heap_bytes > 0,
        "validator must accept chunk within scratch budget and estimate load heap",
    )?;

    // 9. GETIMPORT whose cached K[D] is a non-nil constant (e.g. a number) bypasses
    //    global lookup in a safe env, so it must NOT set `main_requires_scene3d_at_load`
    //    even if its AUX path names `Quat.identity`.
    let mut cached_getimport_chunk = vec![3u8, 2]; // v3, 2 strings
    cached_getimport_chunk.push(4);
    cached_getimport_chunk.extend_from_slice(b"Quat");
    cached_getimport_chunk.push(8);
    cached_getimport_chunk.extend_from_slice(b"identity");
    cached_getimport_chunk.push(1); // 1 proto
    cached_getimport_chunk.extend_from_slice(&[2, 0, 0, 0]);
    cached_getimport_chunk.push(3); // sizecode = 3 (GETIMPORT + AUX + RETURN)
    // GETIMPORT r0, K[2] (number 7.0), AUX = Quat.identity (count=2, k0="Quat", k1="identity")
    let getimport_insn: u32 = u32::from(op::GETIMPORT) | (2u32 << 16);
    let getimport_aux: u32 = (2u32 << 30) | (1u32 << 10);
    let ret_r0: u32 = u32::from(op::RETURN) | (2u32 << 16);
    cached_getimport_chunk.extend_from_slice(&getimport_insn.to_le_bytes());
    cached_getimport_chunk.extend_from_slice(&getimport_aux.to_le_bytes());
    cached_getimport_chunk.extend_from_slice(&ret_r0.to_le_bytes());
    cached_getimport_chunk.push(3); // sizek = 3
    cached_getimport_chunk.extend_from_slice(&[tag::CONSTANT_STRING, 1]); // k0 = "Quat"
    cached_getimport_chunk.extend_from_slice(&[tag::CONSTANT_STRING, 2]); // k1 = "identity"
    cached_getimport_chunk.push(tag::CONSTANT_NUMBER);
    cached_getimport_chunk.extend_from_slice(&7.0f64.to_le_bytes()); // k2 = 7.0 (non-nil!)
    cached_getimport_chunk.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    let cached_summary = crate::validate_bytecode_summary(&cached_getimport_chunk)
        .map_err(|e| Error::Host(e.to_string()))?;
    check(
        !cached_summary.main_requires_scene3d_at_load,
        "GETIMPORT with non-nil cached K[D] must not classify as unconditional Scene3D load",
    )
}

#[test]
fn weak_kv_table_string_slot_reuse_compares_full_str_id() -> TestResult {
    let mut vm = Vm::new()?;
    let t = vm.create_table()?;
    let mt = vm.create_table()?;
    mt.raw_set(&mut vm, "__mode", "kv")?;
    t.set_metatable(&mut vm, Some(&mt))?;

    // Insert a string key and collectable value, clear via GC so the string's
    // arena slot is freed while the weak table retains a nil-valued node.
    {
        let old_key = vm.create_string(b"old_weak_key_alpha")?;
        let old_val = vm.create_table()?;
        t.raw_set(&mut vm, &old_key, &old_val)?;
    }
    vm.collect();

    // Allocate fresh strings to reuse the freed string arena slot, then write
    // into `t` and iterate with `next(t, new_key)` (which must not throw
    // `invalid key to 'next'`).
    let next_fn: Function = vm.globals()?.get(&mut vm, "next")?;
    for i in 0..8u32 {
        let new_key = vm.create_string(format!("new_weak_key_{i}").as_bytes())?;
        let new_val = vm.create_table()?;
        t.raw_set(&mut vm, &new_key, &new_val)?;
        let _ = next_fn.call::<_, MultiValue>(&mut vm, (&t, &new_key))?;
    }

    // Same check when the entry was explicitly cleared to `nil` before GC
    // (`Table::trace` skips weak-kv tables to preserve C++ reusable-node order,
    // so string lookups must compare full `StrId` rather than arena index alone).
    let t2 = vm.create_table()?;
    t2.set_metatable(&mut vm, Some(&mt))?;
    {
        let old_key = vm.create_string(b"old_weak_nil_before_gc")?;
        t2.raw_set(&mut vm, &old_key, true)?;
        t2.raw_set(&mut vm, &old_key, Value::Nil)?;
    }
    vm.collect();
    for i in 0..8u32 {
        let new_key = vm.create_string(format!("reused_weak_key_{i}").as_bytes())?;
        t2.raw_set(&mut vm, &new_key, true)?;
        let _ = next_fn.call::<_, MultiValue>(&mut vm, (&t2, &new_key))?;
    }
    Ok(())
}

/// Encodes a minimal raw Luau v3 chunk (one proto, no line/debug info).
fn v3_chunk(
    strings: &[&[u8]],
    maxstacksize: u8,
    numparams: u8,
    code: &[u32],
    constants: &[u8],
    const_count: u8,
) -> Vec<u8> {
    let mut chunk = vec![3u8, strings.len() as u8];
    for s in strings {
        chunk.push(s.len() as u8);
        chunk.extend_from_slice(s);
    }
    chunk.extend_from_slice(&[1, maxstacksize, numparams, 0, 0, code.len() as u8]);
    for &w in code {
        chunk.extend_from_slice(&w.to_le_bytes());
    }
    chunk.push(const_count);
    chunk.extend_from_slice(constants);
    chunk.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // sizep, linedefined, debugname, lineinfo, debuginfo, mainid
    chunk
}

#[test]
fn vector_add_number_errors_while_mul_div_idiv_neg_and_components_inline() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let ret1 = |a: u8| -> u32 { insn_abc(op::RETURN, a, 2, 0) };
    let mut vm = Vm::new()?;
    let v = [2.0f32, 5.0, -7.0];

    // `v + 1` must error (never inline vector + number).
    let add_chunk = v3_chunk(&[], 4, 2, &[insn_abc(op::ADD, 2, 0, 1), ret1(2)], &[], 0);
    let add_fn = vm.load(b"vec_add_num", &add_chunk)?;
    check(
        add_fn.call::<_, Value>(&mut vm, (v, 1.0f64)).is_err(),
        "vector + number must raise an error",
    )?;

    // `v - 1` must error (never inline vector - number).
    let sub_chunk = v3_chunk(&[], 4, 2, &[insn_abc(op::SUB, 2, 0, 1), ret1(2)], &[], 0);
    let sub_fn = vm.load(b"vec_sub_num", &sub_chunk)?;
    check(
        sub_fn.call::<_, Value>(&mut vm, (v, 1.0f64)).is_err(),
        "vector - number must raise an error",
    )?;

    // `v * 2`, `10 / v`, `v // 2`, `-v`, and `v.X` / `v.y` / `v.Z`.
    let mul_chunk = v3_chunk(&[], 4, 2, &[insn_abc(op::MUL, 2, 0, 1), ret1(2)], &[], 0);
    let mul_fn = vm.load(b"vec_mul", &mul_chunk)?;
    let got: [f32; 3] = mul_fn.call(&mut vm, (v, 2.0f64))?;
    check(got == [4.0, 10.0, -14.0], "vector * number")?;

    let idiv_chunk = v3_chunk(&[], 4, 2, &[insn_abc(op::IDIV, 2, 0, 1), ret1(2)], &[], 0);
    let idiv_fn = vm.load(b"vec_idiv", &idiv_chunk)?;
    let got: [f32; 3] = idiv_fn.call(&mut vm, (v, 2.0f64))?;
    check(got == [1.0, 2.0, -4.0], "vector // number")?;

    let neg_chunk = v3_chunk(&[], 4, 1, &[insn_abc(op::MINUS, 1, 0, 0), ret1(1)], &[], 0);
    let neg_fn = vm.load(b"vec_neg", &neg_chunk)?;
    let got: [f32; 3] = neg_fn.call(&mut vm, v)?;
    check(got == [-2.0, -5.0, 7.0], "-vector")?;

    // Constant 0 = string 1 ("X").
    let comp_chunk = v3_chunk(
        &[b"X"],
        4,
        1,
        &[insn_abc(op::GETTABLEKS, 1, 0, 0), 0u32, ret1(1)],
        &[crate::bytecode::tag::CONSTANT_STRING, 1u8],
        1,
    );
    let comp_fn = vm.load(b"vec_comp", &comp_chunk)?;
    let x: f64 = comp_fn.call(&mut vm, v)?;
    check(x == 2.0, "vector.X fast path")
}

#[test]
fn multihop_index_cycle_fires_at_exact_max_meta_chain() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let limits = Limits {
        max_meta_chain: 3,
        ..Limits::default()
    };
    let mut vm = Vm::with_limits(limits)?;

    // 3-table chain: t0 -> t1 -> t2 (depth 3 = max_meta_chain): reading `t0.k` succeeds.
    let t0 = vm.create_table()?;
    let t1 = vm.create_table()?;
    let t2 = vm.create_table()?;
    t2.raw_set(&mut vm, "k", 42.0)?;
    let mt0 = vm.create_table()?;
    mt0.raw_set(&mut vm, "__index", &t1)?;
    t0.set_metatable(&mut vm, Some(&mt0))?;
    let mt1 = vm.create_table()?;
    mt1.raw_set(&mut vm, "__index", &t2)?;
    t1.set_metatable(&mut vm, Some(&mt1))?;

    let get_chunk = v3_chunk(
        &[b"k"],
        4,
        1,
        &[
            insn_abc(op::GETTABLEKS, 1, 0, 0),
            0u32,
            insn_abc(op::RETURN, 1, 2, 0),
        ],
        &[crate::bytecode::tag::CONSTANT_STRING, 1u8],
        1,
    );
    let get_fn = vm.load(b"get_k", &get_chunk)?;
    let val: f64 = get_fn.call(&mut vm, &t0)?;
    check(val == 42.0, "3-hop chain within max_meta_chain succeeds")?;

    // Now close a cycle t2 -> t0 and clear `t2.k`: must raise `'__index' chain too long`.
    t2.raw_set(&mut vm, "k", Value::Nil)?;
    let mt2 = vm.create_table()?;
    mt2.raw_set(&mut vm, "__index", &t0)?;
    t2.set_metatable(&mut vm, Some(&mt2))?;
    let err = get_fn.call::<_, Value>(&mut vm, &t0);
    check(
        matches!(err, Err(Error::Lua { ref message, .. }) if String::from_utf8_lossy(message).contains("chain too long")),
        "__index cycle must error at exact max_meta_chain",
    )
}

#[test]
fn getimport_nil_global_falls_back_to_env_index_metamethod() -> TestResult {
    use crate::bytecode::op;
    let insn_ad = |o: u8, a: u8, d: i16| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(d as u16) << 16)
    };
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let mut vm = Vm::new()?;
    let g = vm.globals()?;
    let gmt = vm.create_table()?;
    let fallback = vm.create_table()?;
    fallback.raw_set(&mut vm, "missing_global", 99.0)?;
    gmt.raw_set(&mut vm, "__index", &fallback)?;
    g.set_metatable(&mut vm, Some(&gmt))?;

    // Constants: k[0] = "missing_global", k[1] = IMPORT(count=1, k0=0)
    let import_id: u32 = 1u32 << 30;
    let mut consts = vec![
        crate::bytecode::tag::CONSTANT_STRING,
        1u8,
        crate::bytecode::tag::CONSTANT_IMPORT,
    ];
    consts.extend_from_slice(&import_id.to_le_bytes());
    let chunk = v3_chunk(
        &[b"missing_global"],
        4,
        0,
        &[
            insn_ad(op::GETIMPORT, 0, 1),
            import_id,
            insn_abc(op::RETURN, 0, 2, 0),
        ],
        &consts,
        2,
    );
    let f = vm.load(b"getimport_meta", &chunk)?;
    let got: f64 = f.call(&mut vm, ())?;
    check(
        got == 99.0,
        "GETIMPORT of nil global must fall back to env __index",
    )
}

#[test]
fn string_rep_checks_oom_before_intern_hit() -> TestResult {
    let mut vm = Vm::new()?;
    let string_lib: Table = vm.globals()?.get(&mut vm, "string")?;
    let rep_fn: Function = string_lib.get(&mut vm, "rep")?;
    // First intern an 8192-byte repeated string so it lives in the intern table.
    let pat = vm.create_string(b"abcdefgh")?;
    let first: crate::LuaString = rep_fn.call(&mut vm, (&pat, 1024i64))?;
    check(first.as_bytes(&vm)?.len() == 8192, "initial rep length")?;

    // Lower memory limit below `used + 8192`: must fail with OOM even though the
    // repeated string is already interned and anchored by `first`.
    let used = vm.used_memory();
    vm.set_memory_limit(Some(used.saturating_add(1024)));
    let err = rep_fn.call::<_, crate::LuaString>(&mut vm, (&pat, 1024i64));
    check(
        matches!(
            err,
            Err(Error::Lua {
                kind: crate::ErrorKind::Memory,
                ..
            })
        ),
        "string.rep must check budget before taking intern-hit path",
    )
}

#[test]
fn string_format_fast_preserves_nul_and_tostring_metamethod() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let mut vm = Vm::new()?;
    let string_lib: Table = vm.globals()?.get(&mut vm, "string")?;
    let format_fn: Function = string_lib.get(&mut vm, "format")?;

    // Wrapper Lua chunk: `return r0(r1, r2)` executed via `op::CALL` so
    // `NativeFn::Format`'s frameless `format_fast` dispatch runs!
    let call2_chunk = v3_chunk(
        &[],
        6,
        3,
        &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
        &[],
        0,
    );
    let call2 = vm.load(b"call_format2", &call2_chunk)?;

    // 1. `%s` with empty form preserves embedded NUL verbatim.
    let nul_str = vm.create_string(b"a\0b")?;
    let s1: crate::LuaString = call2.call(&mut vm, (&format_fn, "%s", &nul_str))?;
    check(s1.as_bytes(&vm)? == b"a\0b", "%s preserves embedded NUL")?;

    // 2. `%5s` with non-empty form truncates at NUL before padding.
    let s2: crate::LuaString = call2.call(&mut vm, (&format_fn, "%5s", &nul_str))?;
    check(s2.as_bytes(&vm)? == b"    a", "%5s truncates at NUL")?;

    // 3. Exact-integer `%f` preserves -0.0 sign bit.
    let s3: crate::LuaString = call2.call(&mut vm, (&format_fn, "%f", -0.0f64))?;
    check(s3.as_bytes(&vm)? == b"-0.000000", "%f preserves -0.0")?;

    // 4. `%*` on a table with `__tostring` falls back cleanly and invokes it.
    let t = vm.create_table()?;
    let mt = vm.create_table()?;
    let tostr = vm.create_function("tbl_tostr", |_, _: Value| Ok("custom-tbl"))?;
    mt.raw_set(&mut vm, "__tostring", &tostr)?;
    t.set_metatable(&mut vm, Some(&mt))?;
    let s4: crate::LuaString = call2.call(&mut vm, (&format_fn, "v=%*", &t))?;
    check(
        s4.as_bytes(&vm)? == b"v=custom-tbl",
        "%* invokes table __tostring",
    )?;

    // 5. `%*` on a string respects `getmetatable("").__tostring` when installed.
    let getmt: Function = vm.globals()?.get(&mut vm, "getmetatable")?;
    let str_mt: Table = getmt.call(&mut vm, "")?;
    let str_tostr = vm.create_function("str_tostr", |_, _: Value| Ok("custom-str"))?;
    str_mt.raw_set(&mut vm, "__tostring", &str_tostr)?;
    let s5: crate::LuaString = call2.call(&mut vm, (&format_fn, "s=%*", "hi"))?;
    check(
        s5.as_bytes(&vm)? == b"s=custom-str",
        "%* respects string metatable __tostring",
    )
}

#[test]
fn table_sort_fast_handles_nan_neg_zero_strings_and_readonly_empty() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let mut vm = Vm::new()?;
    let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
    let sort_fn: Function = table_lib.get(&mut vm, "sort")?;
    let freeze_fn: Function = table_lib.get(&mut vm, "freeze")?;

    // Wrapper Lua chunk: `r0(r1); return` via `op::CALL` so `NativeFn::Sort` runs framelessly.
    let call1_chunk = v3_chunk(
        &[],
        4,
        2,
        &[insn_abc(op::CALL, 0, 2, 1), insn_abc(op::RETURN, 0, 1, 0)],
        &[],
        0,
    );
    let call1 = vm.load(b"call_sort1", &call1_chunk)?;

    // 1. Readonly empty and 1-element tables must still error.
    let empty = vm.create_table()?;
    let frozen_empty: Table = freeze_fn.call(&mut vm, &empty)?;
    check(
        call1
            .call::<_, ()>(&mut vm, (&sort_fn, &frozen_empty))
            .is_err(),
        "table.sort on frozen empty table must error",
    )?;
    let one = vm.create_table()?;
    one.raw_set(&mut vm, 1i64, 1.0)?;
    let frozen_one: Table = freeze_fn.call(&mut vm, &one)?;
    check(
        call1
            .call::<_, ()>(&mut vm, (&sort_fn, &frozen_one))
            .is_err(),
        "table.sort on frozen 1-element table must error",
    )?;

    // 2. Numeric array containing `-0.0` and `+0.0` preserves the `-0.0` sign bit.
    let neg_zero_bits = (-0.0f64).to_bits();
    let t_nz = vm.create_table()?;
    for (idx, val) in [3.0f64, 0.0, -2.0, -0.0, 1.0].into_iter().enumerate() {
        t_nz.raw_set(&mut vm, (idx as i64).saturating_add(1), val)?;
    }
    call1.call::<_, ()>(&mut vm, (&sort_fn, &t_nz))?;
    let mut saw_neg_zero = false;
    let mut prev = f64::NEG_INFINITY;
    for i in 1..=5i64 {
        let v: f64 = t_nz.raw_get(&mut vm, i)?;
        check(v >= prev, "sorted numeric order with -0.0")?;
        if v.to_bits() == neg_zero_bits {
            saw_neg_zero = true;
        }
        prev = v;
    }
    check(saw_neg_zero, "table.sort must preserve -0.0 sign bit")?;

    // 3. Numeric array containing NaN completes cleanly without panicking.
    let t_nan = vm.create_table()?;
    for (idx, val) in [3.0f64, f64::NAN, 1.0, 2.0, f64::NAN, 0.0]
        .into_iter()
        .enumerate()
    {
        t_nan.raw_set(&mut vm, (idx as i64).saturating_add(1), val)?;
    }
    call1.call::<_, ()>(&mut vm, (&sort_fn, &t_nan))?;
    let mut nan_count = 0usize;
    for i in 1..=6i64 {
        let v: f64 = t_nan.raw_get(&mut vm, i)?;
        if v.is_nan() {
            nan_count = nan_count.saturating_add(1);
        }
    }
    check(nan_count == 2, "NaN elements preserved after sort")?;

    // 4. Homogeneous string array sorts byte-lexicographically.
    let t_str = vm.create_table()?;
    for (idx, s) in ["pear", "apple", "\0z", "banana"].into_iter().enumerate() {
        let ls = vm.create_string(s.as_bytes())?;
        t_str.raw_set(&mut vm, (idx as i64).saturating_add(1), &ls)?;
    }
    call1.call::<_, ()>(&mut vm, (&sort_fn, &t_str))?;
    let expected: [&[u8]; 4] = [b"\0z", b"apple", b"banana", b"pear"];
    for (idx, exp) in expected.into_iter().enumerate() {
        let got: crate::LuaString = t_str.raw_get(&mut vm, (idx as i64).saturating_add(1))?;
        check(got.as_bytes(&vm)? == exp, "sorted string element")?;
    }
    Ok(())
}

#[test]
fn coroutine_fast_yield_preserves_debug_traceback_info_and_pcall_unwind() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let mut vm = Vm::new()?;
    let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
    let co_create: Function = co_lib.get(&mut vm, "create")?;
    let co_resume: Function = co_lib.get(&mut vm, "resume")?;
    let co_yield: Function = co_lib.get(&mut vm, "yield")?;
    let pcall_fn: Function = vm.globals()?.get(&mut vm, "pcall")?;
    let debug_lib: Table = vm.globals()?.get(&mut vm, "debug")?;
    let dbg_info: Function = debug_lib.get(&mut vm, "info")?;
    let dbg_tb: Function = debug_lib.get(&mut vm, "traceback")?;

    // Inner Lua function: `local r = coroutine.yield(x); return r + 10`
    // Globals/args: r0 = coroutine.yield, r1 = x.
    // CALL r0, b=2 (1 arg), c=2 (1 result) -> r0 = resume arg
    // ADDK r0, r0, k0 (10.0) -> RETURN r0, b=2 (1 result)
    let mut k_ten = vec![crate::bytecode::tag::CONSTANT_NUMBER];
    k_ten.extend_from_slice(&10.0f64.to_le_bytes());
    let inner_chunk = v3_chunk(
        &[],
        4,
        2,
        &[
            insn_abc(op::CALL, 0, 2, 2),
            insn_abc(op::ADDK, 0, 0, 0),
            insn_abc(op::RETURN, 0, 2, 0),
        ],
        &k_ten,
        1,
    );
    let inner_fn = vm.load(b"yield_inner", &inner_chunk)?;

    // Coroutine body: `local ok, v = pcall(inner, yield_fn, x); return ok, v`
    // Params: r0 = pcall, r1 = inner, r2 = yield_fn, r3 = x.
    // CALL r0, b=4 (3 args), c=3 (2 results -> r0, r1)
    // RETURN r0, b=3 (2 results)
    let body_chunk = v3_chunk(
        &[],
        6,
        4,
        &[insn_abc(op::CALL, 0, 4, 3), insn_abc(op::RETURN, 0, 3, 0)],
        &[],
        0,
    );
    let body_fn = vm.load(b"pcall_yield_body", &body_chunk)?;

    // Driver: `return resume_fn(co, a1, a2, a3, a4)` via `op::CALL` so `CoResume` fast path runs.
    // Params: r0 = resume_fn, r1 = co, r2..r5 = args (5 args to resume -> b=6, c=0 MULTRET)
    let resume5_chunk = v3_chunk(
        &[],
        8,
        6,
        &[insn_abc(op::CALL, 0, 6, 0), insn_abc(op::RETURN, 0, 0, 0)],
        &[],
        0,
    );
    let resume5 = vm.load(b"resume5_driver", &resume5_chunk)?;

    // Driver 2: `return resume_fn(co, val)` (2 args to resume -> b=3, c=0 MULTRET)
    let resume2_chunk = v3_chunk(
        &[],
        6,
        3,
        &[insn_abc(op::CALL, 0, 3, 0), insn_abc(op::RETURN, 0, 0, 0)],
        &[],
        0,
    );
    let resume2 = vm.load(b"resume2_driver", &resume2_chunk)?;

    // Outer Lua wrapper `outer(f, ...) -> return f(...)` so the inner Lua
    // driver frame has `!Frame::PENDING` and exercises the direct
    // `enter_co_yield` fast path (not only the `BOUNDARY` fallback).
    let wrap_call_chunk = v3_chunk(
        &[],
        10,
        7,
        &[insn_abc(op::CALL, 0, 7, 0), insn_abc(op::RETURN, 0, 0, 0)],
        &[],
        0,
    );
    let wrap_call = vm.load(b"outer_driver", &wrap_call_chunk)?;

    // Create coroutine and run first resume -> yields `7.0` from inside `pcall`.
    let co: crate::Thread = co_create.call(&mut vm, &body_fn)?;
    let first: crate::MultiValue = wrap_call.call(
        &mut vm,
        (
            &resume5, &co_resume, &co, &pcall_fn, &inner_fn, &co_yield, 7.0f64,
        ),
    )?;
    check(first.len() == 2, "first resume returns ok, yielded")?;
    check(
        matches!(first.0.first(), Some(Value::Boolean(true))),
        "first resume succeeded",
    )?;
    check(
        matches!(first.0.get(1), Some(Value::Number(n)) if *n == 7.0),
        "yielded value is 7",
    )?;

    // While suspended after fast `enter_co_yield`, `debug.info(co, 0, "n")`
    // must see `yield`, and `debug.traceback(co)` must include `yield_inner`
    // and `pcall_yield_body`.
    let (level0_fn, level0_name): (Function, crate::LuaString) =
        dbg_info.call(&mut vm, (&co, 0i64, "fn"))?;
    check(
        level0_name.as_bytes(&vm)? == b"yield",
        "level 0 while suspended must be coroutine.yield",
    )?;
    let _ = level0_fn;
    let tb: crate::LuaString = dbg_tb.call(&mut vm, &co)?;
    let tb_bytes = tb.as_bytes(&vm)?;
    check(
        tb_bytes
            .windows(b"yield_inner".len())
            .any(|w| w == b"yield_inner"),
        "traceback contains yield_inner",
    )?;
    check(
        tb_bytes
            .windows(b"pcall_yield_body".len())
            .any(|w| w == b"pcall_yield_body"),
        "traceback contains pcall_yield_body",
    )?;

    // Second resume passes `32.0` -> inner returns `42.0` through `pcall` -> body returns `true, 42.0`.
    let second: crate::MultiValue = resume2.call(&mut vm, (&co_resume, &co, 32.0f64))?;
    check(second.len() == 3, "second resume returns true, true, 42")?;
    check(
        matches!(second.0.first(), Some(Value::Boolean(true))),
        "resume ok",
    )?;
    check(
        matches!(second.0.get(1), Some(Value::Boolean(true))),
        "pcall ok",
    )?;
    check(
        matches!(second.0.get(2), Some(Value::Number(n)) if *n == 42.0),
        "pcall result is 42",
    )?;
    check(vm.accounting_drift() == 0, "no drift")
}

#[test]
fn coroutine_exec_pooling_and_accounting_drift_zero() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let mut vm = Vm::new()?;
    let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
    let co_create: Function = co_lib.get(&mut vm, "create")?;
    let co_resume: Function = co_lib.get(&mut vm, "resume")?;
    let co_wrap: Function = co_lib.get(&mut vm, "wrap")?;
    let co_yield: Function = co_lib.get(&mut vm, "yield")?;
    let co_close: Function = co_lib.get(&mut vm, "close")?;

    // Body: `local f, x = ...; f(x); return x` (call placed above live locals r0, r1).
    let body_chunk = v3_chunk(
        &[],
        6,
        2,
        &[
            insn_abc(op::MOVE, 2, 0, 0),
            insn_abc(op::MOVE, 3, 1, 0),
            insn_abc(op::CALL, 2, 2, 1),
            insn_abc(op::RETURN, 1, 2, 0),
        ],
        &[],
        0,
    );
    let body_fn = vm.load(b"pool_body", &body_chunk)?;

    // Fast Lua caller for `wrap(yield_fn, x)` / `resume(co, yield_fn, x)`.
    let call2_chunk = v3_chunk(
        &[],
        6,
        3,
        &[insn_abc(op::CALL, 0, 3, 0), insn_abc(op::RETURN, 0, 0, 0)],
        &[],
        0,
    );
    let call2 = vm.load(b"pool_call2", &call2_chunk)?;
    let call3_chunk = v3_chunk(
        &[],
        6,
        4,
        &[insn_abc(op::CALL, 0, 4, 0), insn_abc(op::RETURN, 0, 0, 0)],
        &[],
        0,
    );
    let call3 = vm.load(b"pool_call3", &call3_chunk)?;

    // Round 1: create, resume, yield, close half & finish half, then sweep into pool.
    for i in 0..40i64 {
        if i % 2 == 0 {
            let co: crate::Thread = co_create.call(&mut vm, &body_fn)?;
            let _: crate::MultiValue =
                call3.call(&mut vm, (&co_resume, &co, &co_yield, i as f64))?;
            let (closed,): (bool,) = co_close.call(&mut vm, &co)?;
            check(closed, "coroutine.close succeeded")?;
        } else {
            let wrapped: Function = co_wrap.call(&mut vm, &body_fn)?;
            let y: f64 = call2.call(&mut vm, (&wrapped, &co_yield, i as f64))?;
            check(y == i as f64, "wrap yield value")?;
            let done: f64 = call2.call(&mut vm, (&wrapped, &co_yield, i as f64))?;
            check(done == i as f64, "wrap return value")?;
        }
    }
    check(vm.accounting_drift() == 0, "drift 0 after round 1")?;

    // Trigger incremental steps, then recreate coroutines (reusing pooled Exec buffers).
    let _ = vm.gc_step(64);
    check(vm.accounting_drift() == 0, "drift 0 after gc_step")?;

    for i in 0..40i64 {
        let wrapped: Function = co_wrap.call(&mut vm, &body_fn)?;
        let y: f64 = call2.call(&mut vm, (&wrapped, &co_yield, i as f64))?;
        check(y == i as f64, "pooled wrap yield value")?;
        let done: f64 = call2.call(&mut vm, (&wrapped, &co_yield, i as f64))?;
        check(done == i as f64, "pooled wrap return value")?;
    }
    check(vm.accounting_drift() == 0, "drift 0 after pooled round 2")?;

    // Full GC drains `exec_pool` cleanly with zero drift.
    let _ = vm.full_gc();
    check(vm.accounting_drift() == 0, "drift 0 after full_gc")
}

#[test]
fn table_buffer_pooling_and_accounting_drift_zero() -> TestResult {
    let mut vm = Vm::new()?;
    let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
    let pack: Function = table_lib.get(&mut vm, "pack")?;

    // Round 1: allocate small array+hash tables (`table.pack`) and hash-only
    // tables (`create_table`), then sweep them into `Heap::table_pools`.
    for i in 0..80i64 {
        let packed: Table = pack.call(&mut vm, (i as f64, (i + 1) as f64, (i + 2) as f64))?;
        let n: f64 = packed.get(&mut vm, "n")?;
        check(n == 3.0, "round 1 packed.n == 3")?;
        let t = vm.create_table()?;
        t.set(&mut vm, "a", i as f64)?;
        t.set(&mut vm, "b", (i + 10) as f64)?;
        let a: f64 = t.get(&mut vm, "a")?;
        check(a == i as f64, "round 1 hash a")?;
    }
    check(vm.accounting_drift() == 0, "drift 0 after round 1")?;

    // Incremental GC sweeps dead tables into `table_pools` without draining.
    let _ = vm.gc_step(256);
    check(vm.accounting_drift() == 0, "drift 0 after gc_step")?;

    // Round 2: reuse pooled buffers and confirm zero stale keys/values.
    for i in 0..80i64 {
        let packed: Table = pack.call(&mut vm, (i as f64, (i + 5) as f64, (i + 9) as f64))?;
        let v1: f64 = packed.get(&mut vm, 1)?;
        let v3: f64 = packed.get(&mut vm, 3)?;
        let n: f64 = packed.get(&mut vm, "n")?;
        check(
            v1 == i as f64 && v3 == (i + 9) as f64 && n == 3.0,
            "round 2 recycled table values match",
        )?;
        let stale: Option<f64> = packed.get(&mut vm, "a")?;
        check(stale.is_none(), "recycled table has no stale hash key")?;
    }
    check(vm.accounting_drift() == 0, "drift 0 after pooled round 2")?;

    // Full GC drains pools; installing a memory limit drops them with 0 drift.
    let _ = vm.full_gc();
    check(vm.accounting_drift() == 0, "drift 0 after full_gc")?;
    let used = vm.used_memory();
    vm.set_memory_limit(Some(used.saturating_add(64 * 1024)));
    let _ = vm.full_gc();
    check(
        vm.accounting_drift() == 0,
        "drift 0 after set_memory_limit + full_gc",
    )
}

#[test]
fn coroutine_fast_resume_enforces_max_c_calls_and_iterative_finish() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let insn_ad = |o: u8, a: u8, d: i16| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(d as u16) << 16)
    };
    let limits = Limits {
        max_c_calls: 12,
        ..Limits::default()
    };
    let mut vm = Vm::with_limits(limits)?;
    let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
    let co_create: Function = co_lib.get(&mut vm, "create")?;
    let co_resume: Function = co_lib.get(&mut vm, "resume")?;

    // Recursive nested coroutine:
    // fn(self_fn, create_fn, resume_fn, depth):
    //   if depth <= 0 then return 99 end
    //   local co = create_fn(self_fn)
    //   return resume_fn(co, self_fn, create_fn, resume_fn, depth - 1)
    let mut k_bytes = vec![crate::bytecode::tag::CONSTANT_NUMBER];
    k_bytes.extend_from_slice(&0.0f64.to_le_bytes());
    k_bytes.push(crate::bytecode::tag::CONSTANT_NUMBER);
    k_bytes.extend_from_slice(&1.0f64.to_le_bytes());
    k_bytes.push(crate::bytecode::tag::CONSTANT_NUMBER);
    k_bytes.extend_from_slice(&99.0f64.to_le_bytes());
    let nested_chunk = v3_chunk(
        &[],
        12,
        4,
        &[
            // r4 = 0.0; if not (r3 <= r4) goto +3 (skips aux + LOADK + RETURN)
            insn_ad(op::LOADK, 4, 0),
            insn_ad(op::JUMPIFNOTLE, 3, 3),
            4,
            // return 99.0
            insn_ad(op::LOADK, 5, 2),
            insn_abc(op::RETURN, 5, 2, 0),
            // r5 = create_fn(self_fn) -> r5 = co
            insn_abc(op::MOVE, 5, 1, 0),
            insn_abc(op::MOVE, 6, 0, 0),
            insn_abc(op::CALL, 5, 2, 2),
            // r6 = resume_fn, r7 = co, r8 = self_fn, r9 = create_fn, r10 = resume_fn, r11 = depth - 1
            insn_abc(op::MOVE, 6, 2, 0),
            insn_abc(op::MOVE, 7, 5, 0),
            insn_abc(op::MOVE, 8, 0, 0),
            insn_abc(op::MOVE, 9, 1, 0),
            insn_abc(op::MOVE, 10, 2, 0),
            insn_abc(op::SUBK, 11, 3, 1),
            insn_abc(op::CALL, 6, 6, 0),
            insn_abc(op::RETURN, 6, 0, 0),
        ],
        &k_bytes,
        3,
    );
    let nested_fn = vm.load(b"nested_co", &nested_chunk)?;

    // Depth 8 fits under max_c_calls = 12 and unwinds iteratively across all 8 levels.
    let ok_vals: crate::MultiValue =
        nested_fn.call(&mut vm, (&nested_fn, &co_create, &co_resume, 8.0f64))?;
    check(
        matches!(ok_vals.0.last(), Some(Value::Number(n)) if *n == 99.0),
        "depth 8 nested coroutine returns 99",
    )?;
    check(
        ok_vals
            .0
            .iter()
            .take(8)
            .all(|v| matches!(v, Value::Boolean(true))),
        "all 8 resume frames returned true",
    )?;

    // Depth 15 hits max_c_calls = 12 inside the innermost `coroutine.resume`,
    // which must fall back and return `false, "C stack overflow"`.
    let ovf_vals: crate::MultiValue =
        nested_fn.call(&mut vm, (&nested_fn, &co_create, &co_resume, 15.0f64))?;
    let saw_overflow = ovf_vals.0.iter().any(|v| match v {
        Value::String(s) => s.as_bytes(&vm).is_ok_and(|b| {
            b.windows(b"C stack overflow".len())
                .any(|w| w == b"C stack overflow")
        }),
        _ => false,
    });
    check(
        saw_overflow,
        "fast resume enforces max_c_calls C stack overflow",
    )?;
    check(
        vm.accounting_drift() == 0,
        "drift 0 after nested coroutines",
    )
}

#[test]
fn review_regressions_sort_nil_swap_format_memory_and_stack_limit() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let insn_ad = |o: u8, a: u8, d: i16| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(d as u16) << 16)
    };

    // 1. Custom `table.sort` comparator that writes `nil` into the array before
    // `table_swap_array` swaps it must invalidate `aboundary` so `#t` matches Luau.
    {
        let mut vm = Vm::new()?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let sort_fn: Function = table_lib.get(&mut vm, "sort")?;
        let t = vm.create_table()?;
        t.raw_set(&mut vm, 1i64, 2.0f64)?;
        t.raw_set(&mut vm, 2i64, 1.0f64)?;
        let t_handle = t.clone();
        let cmp = vm.create_function("nil_mut_cmp", move |vm, (a, b): (f64, f64)| {
            t_handle.raw_set(vm, 2i64, Value::Nil)?;
            Ok(a < b)
        })?;
        sort_fn.call::<_, ()>(&mut vm, (&t, &cmp))?;
        check(
            t.raw_len(&vm)? == 2,
            "table.sort nil swap invalidates aboundary so #t == 2",
        )?;
        check(
            matches!(t.raw_get::<_, Value>(&mut vm, 1i64)?, Value::Nil),
            "t[1] is nil after swap",
        )?;
        check(
            t.raw_get::<_, f64>(&mut vm, 2i64)? == 2.0,
            "t[2] is 2.0 after swap",
        )?;
    }

    // 2. `format_fast` formatting an already-interned short string under a tiny
    // remaining memory limit must NOT falsely trip `memory_exhausted`.
    {
        let mut vm = Vm::new()?;
        let str_lib: Table = vm.globals()?.get(&mut vm, "string")?;
        let format_fn: Function = str_lib.get(&mut vm, "format")?;
        let _keep = vm.create_string(b"1.000000")?;
        let call2_chunk = v3_chunk(
            &[],
            6,
            3,
            &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
            &[],
            0,
        );
        let call2 = vm.load(b"fmt_tight_mem", &call2_chunk)?;
        let fmt_s = vm.create_string(b"%f")?;
        // Warm up the main stack once so entering `call2` does not grow the stack.
        let _: crate::LuaString = call2.call(&mut vm, (&format_fn, &fmt_s, 1.0f64))?;
        let used = vm.used_memory();
        vm.set_memory_limit(Some(used.saturating_add(4)));
        let res: crate::LuaString = call2.call(&mut vm, (&format_fn, &fmt_s, 1.0f64))?;
        check(res.as_bytes(&vm)? == b"1.000000", "formatted 1.000000")?;
        check(
            !vm.memory_exhausted(),
            "format_fast on already-interned string must not trip memory_exhausted",
        )?;
    }

    // 3. `format_fast` must enforce `max_stack_slots` (`base + nargs + MIN_STACK`),
    // matching `push_native` when called with many arguments.
    {
        let limits = Limits {
            max_stack_slots: 107,
            ..Limits::default()
        };
        let mut vm = Vm::with_limits(limits)?;
        let str_lib: Table = vm.globals()?.get(&mut vm, "string")?;
        let format_fn: Function = str_lib.get(&mut vm, "format")?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let unpack_fn: Function = table_lib.get(&mut vm, "unpack")?;
        let empty = vm.create_table()?;
        let mut k_bytes = vec![crate::bytecode::tag::CONSTANT_NUMBER];
        k_bytes.extend_from_slice(&1.0f64.to_le_bytes());
        k_bytes.push(crate::bytecode::tag::CONSTANT_NUMBER);
        k_bytes.extend_from_slice(&100.0f64.to_le_bytes());
        // r0 = format_fn, r1 = "constant", r2 = unpack_fn, r3 = empty
        // r4 = 1, r5 = 100 -> CALL r2, b=4, c=0 (MULTRET into r2..r101)
        // CALL r0, b=0 (MULTRET args r1..r101 = 101 args), c=2
        // RETURN r0, b=2
        let chunk = v3_chunk(
            &[],
            8,
            4,
            &[
                insn_ad(op::LOADK, 4, 0),
                insn_ad(op::LOADK, 5, 1),
                insn_abc(op::CALL, 2, 4, 0),
                insn_abc(op::CALL, 0, 0, 2),
                insn_abc(op::RETURN, 0, 2, 0),
            ],
            &k_bytes,
            2,
        );
        let f = vm.load(b"fmt_stack_limit", &chunk)?;
        let res = f.call::<_, Value>(&mut vm, (&format_fn, "constant", &unpack_fn, &empty));
        check(
            res.is_err(),
            "format_fast with 101 args at max_stack_slots=107 must raise stack overflow",
        )?;
    }

    // 4. `format_fast` `%s` enforces the same budget check as framed `format`
    // even for short already-interned strings when allocations are blocked.
    {
        let mut vm = Vm::new()?;
        let str_lib: Table = vm.globals()?.get(&mut vm, "string")?;
        let format_fn: Function = str_lib.get(&mut vm, "format")?;
        let fmt_s = vm.create_string(b"%s")?;
        let hello = vm.create_string(b"hello")?;
        let call2_chunk = v3_chunk(
            &[],
            6,
            3,
            &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
            &[],
            0,
        );
        let call2 = vm.load(b"fmt_s_budget", &call2_chunk)?;
        let _: crate::LuaString = call2.call(&mut vm, (&format_fn, &fmt_s, &hello))?;
        let used = vm.used_memory();
        vm.set_memory_limit(Some(used.saturating_add(2)));
        let res = call2.call::<_, Value>(&mut vm, (&format_fn, &fmt_s, &hello));
        check(
            res.is_err(),
            "format_fast %s must match framed format budget error on 5-byte append with 2-byte budget",
        )?;
    }

    // 5. GC debt carries across native error throws caught by `pcall` so a loop
    // catching thousands of distinct error strings collects them under a budget.
    {
        let mut vm = Vm::new()?;
        let pcall_fn: Function = vm.globals()?.get(&mut vm, "pcall")?;
        let err_fn: Function = vm.globals()?.get(&mut vm, "error")?;
        let chunk = v3_chunk(
            &[],
            6,
            3,
            &[insn_abc(op::CALL, 0, 3, 3), insn_abc(op::RETURN, 0, 2, 0)],
            &[],
            0,
        );
        let run_pcall = vm.load(b"pcall_err_gc", &chunk)?;
        let _: Value = run_pcall.call(&mut vm, (&pcall_fn, &err_fn, 0.0f64))?;
        let base_used = vm.used_memory();
        vm.set_memory_limit(Some(base_used.saturating_add(128 * 1024)));
        for i in 1..=5000i64 {
            let ok: bool = run_pcall.call(&mut vm, (&pcall_fn, &err_fn, i as f64))?;
            check(!ok, "pcall caught error")?;
        }
        check(
            vm.used_memory() < base_used.saturating_add(128 * 1024),
            "caught error strings must be collected by safepoint_if_allocated",
        )?;
        check(vm.accounting_drift() == 0, "drift 0 after error GC loop")?;
    }

    // 6. `format_fast` literal runs, numeric `%s` coercion, and `string.rep(s, 1)`
    // all preserve budget errors identically to framed calls under tight limits.
    {
        let mut vm = Vm::new()?;
        let str_lib: Table = vm.globals()?.get(&mut vm, "string")?;
        let format_fn: Function = str_lib.get(&mut vm, "format")?;
        let rep_fn: Function = str_lib.get(&mut vm, "rep")?;
        let lit = vm.create_string(b"literal output")?;
        let fmt_s_bang = vm.create_string(b"%s!")?;
        let _keep_42 = vm.create_string(b"42!")?;
        let unrelated = vm.create_string(b"unrelated")?;

        let call1_chunk = v3_chunk(
            &[],
            4,
            2,
            &[insn_abc(op::CALL, 0, 2, 2), insn_abc(op::RETURN, 0, 2, 0)],
            &[],
            0,
        );
        let call2_chunk = v3_chunk(
            &[],
            6,
            3,
            &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
            &[],
            0,
        );
        let call1 = vm.load(b"fmt_lit_budget", &call1_chunk)?;
        let call2 = vm.load(b"fmt_num_s_budget", &call2_chunk)?;
        let _: crate::LuaString = call1.call(&mut vm, (&format_fn, &lit))?;
        let _: crate::LuaString = call2.call(&mut vm, (&rep_fn, &unrelated, 1.0f64))?;

        let used = vm.used_memory();
        vm.set_memory_limit(Some(used.saturating_add(2)));
        check(
            call1.call::<_, Value>(&mut vm, (&format_fn, &lit)).is_err(),
            "literal format_fast must fail under 2-byte budget",
        )?;
        check(
            call2
                .call::<_, Value>(&mut vm, (&rep_fn, &unrelated, 1.0f64))
                .is_err(),
            "string.rep(s, 1) must fail under 2-byte budget",
        )?;
        vm.set_memory_limit(Some(used.saturating_add(16)));
        check(
            call2
                .call::<_, Value>(&mut vm, (&format_fn, &fmt_s_bang, 42.0f64))
                .is_err(),
            "numeric %s format_fast must preserve coerce_to_str budget check",
        )?;
    }

    // 7. Fast `pcall` return advances an in-progress GC cycle after restart.
    {
        let mut vm = Vm::new()?;
        let pcall_fn: Function = vm.globals()?.get(&mut vm, "pcall")?;
        let noop = vm.load(
            b"noop",
            &v3_chunk(&[], 2, 0, &[insn_abc(op::RETURN, 0, 1, 0)], &[], 0),
        )?;
        let run_pcall = vm.load(
            b"run_pcall_gc",
            &v3_chunk(
                &[],
                4,
                2,
                &[insn_abc(op::CALL, 0, 2, 1), insn_abc(op::RETURN, 0, 1, 0)],
                &[],
                0,
            ),
        )?;
        vm.set_gc_running(false);
        let weak = vm.create_table()?;
        let mt = vm.create_table()?;
        mt.raw_set(&mut vm, "__mode", "v")?;
        weak.set_metatable(&mut vm, Some(&mt))?;
        {
            let ephemeral = vm.create_table()?;
            weak.raw_set(&mut vm, 1i64, &ephemeral)?;
        }
        vm.gc_tune(crate::GcTune::StepMul, 10_000_000);
        vm.set_gc_running(true);
        for _ in 0..16 {
            run_pcall.call::<_, ()>(&mut vm, (&pcall_fn, &noop))?;
        }
        check(
            matches!(weak.raw_get::<_, Value>(&mut vm, 1i64)?, Value::Nil),
            "pcall fast return must step GC after restart",
        )?;
    }

    // 8. `format_fast` falls back cleanly under tight `%*` budget, lowered
    // over-budget memory limit (`string.format("x")`), and small `max_string_bytes`.
    {
        let mut vm = Vm::new()?;
        let str_lib: Table = vm.globals()?.get(&mut vm, "string")?;
        let format_fn: Function = str_lib.get(&mut vm, "format")?;
        let fmt_star = vm.create_string(b"%*!")?;
        let _keep_star = vm.create_string(b"1234.25!")?;
        let x_lit = vm.create_string(b"x")?;
        let call1 = vm.load(
            b"fmt_over_budget",
            &v3_chunk(
                &[],
                4,
                2,
                &[insn_abc(op::CALL, 0, 2, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        let call2 = vm.load(
            b"fmt_star_budget",
            &v3_chunk(
                &[],
                6,
                3,
                &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        let _: crate::LuaString = call1.call(&mut vm, (&format_fn, &x_lit))?;
        let used = vm.used_memory();
        vm.set_memory_limit(Some(used.saturating_add(16)));
        check(
            call2
                .call::<_, Value>(&mut vm, (&format_fn, &fmt_star, 1234.25f64))
                .is_err(),
            "%* numeric format must fail under 16-byte budget when uninterned",
        )?;
        vm.set_memory_limit(Some(used.saturating_sub(1)));
        check(
            call1
                .call::<_, Value>(&mut vm, (&format_fn, &x_lit))
                .is_err(),
            "literal format must fail when memory limit is below current usage",
        )?;

        let small_limits = Limits {
            max_string_bytes: 20,
            ..Limits::default()
        };
        let mut small_vm = Vm::with_limits(small_limits)?;
        let small_str: Table = small_vm.globals()?.get(&mut small_vm, "string")?;
        let small_fmt: Function = small_str.get(&mut small_vm, "format")?;
        let trunc_spec = small_vm.create_string(b"%.1s")?;
        let small_call2 = small_vm.load(
            b"fmt_small_str_limit",
            &v3_chunk(
                &[],
                6,
                3,
                &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        check(
            small_call2
                .call::<_, Value>(
                    &mut small_vm,
                    (&small_fmt, &trunc_spec, -2.225_073_858_507_201_4e-308_f64),
                )
                .is_err(),
            "%.1s numeric format must enforce max_string_bytes before truncating",
        )?;
    }

    // 9. Vector floor division preserves double-precision intermediate division
    // (`vector(0.5, 0, 0) // 0.1` -> `4.0`, not `5.0`).
    {
        let mut vm = Vm::new()?;
        let idiv_chunk = v3_chunk(
            &[],
            4,
            2,
            &[insn_abc(op::IDIV, 2, 0, 1), insn_abc(op::RETURN, 2, 2, 0)],
            &[],
            0,
        );
        let idiv_fn = vm.load(b"vec_idiv_prec", &idiv_chunk)?;
        let out: [f32; 3] = idiv_fn.call(&mut vm, ([0.5f32, 0.0, 0.0], 0.1f64))?;
        check(
            out == [4.0, 0.0, 0.0],
            "vector(0.5, 0, 0) // 0.1 must preserve f64 division precision (4.0)",
        )?;
    }

    // 10. Fresh coroutine fast-path stack growth matches slow-path two-step growth
    // when `max_stack_slots = 260` and 28 args already grow the stack to 260 slots.
    {
        let limits = Limits {
            max_stack_slots: 260,
            ..Limits::default()
        };
        let mut vm = Vm::with_limits(limits)?;
        let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
        let co_create: Function = co_lib.get(&mut vm, "create")?;
        let co_resume: Function = co_lib.get(&mut vm, "resume")?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let unpack_fn: Function = table_lib.get(&mut vm, "unpack")?;
        let args_tbl = vm.create_table()?;
        for i in 1..=28i64 {
            args_tbl.raw_set(&mut vm, i, i as f64)?;
        }
        let co_body = vm.load(
            b"co_28",
            &v3_chunk(&[], 4, 2, &[insn_abc(op::RETURN, 1, 2, 0)], &[], 0),
        )?;
        let mut k_bytes = vec![crate::bytecode::tag::CONSTANT_NUMBER];
        k_bytes.extend_from_slice(&1.0f64.to_le_bytes());
        k_bytes.push(crate::bytecode::tag::CONSTANT_NUMBER);
        k_bytes.extend_from_slice(&28.0f64.to_le_bytes());
        // r0 = resume, r1 = co, r2 = unpack, r3 = args_tbl, r4 = 1, r5 = 28
        // CALL r2, b=4, c=0 (MULTRET into r2..r29) -> CALL r0, b=0, c=0 -> RETURN r0, b=0
        let driver = vm.load(
            b"resume_28",
            &v3_chunk(
                &[],
                8,
                4,
                &[
                    insn_ad(op::LOADK, 4, 0),
                    insn_ad(op::LOADK, 5, 1),
                    insn_abc(op::CALL, 2, 4, 0),
                    insn_abc(op::CALL, 0, 0, 0),
                    insn_abc(op::RETURN, 0, 0, 0),
                ],
                &k_bytes,
                2,
            ),
        )?;
        let co1: crate::Thread = co_create.call(&mut vm, &co_body)?;
        let _: crate::MultiValue =
            driver.call(&mut vm, (&co_resume, &co1, &unpack_fn, &args_tbl))?;
        let co2: crate::Thread = co_create.call(&mut vm, &co_body)?;
        let used_before = vm.used_memory();
        // Slow path grows co2 stack from 40 -> 260 (+220 slots = +3520 B), not 296 (+4096 B).
        vm.set_memory_limit(Some(used_before.saturating_add(220 * 16)));
        let res: crate::MultiValue =
            driver.call(&mut vm, (&co_resume, &co2, &unpack_fn, &args_tbl))?;
        check(
            matches!(res.0.first(), Some(Value::Boolean(true)))
                && matches!(res.0.get(1), Some(Value::Number(n)) if *n == 2.0),
            "fresh coroutine fast path must match slow-path 260-slot growth budget",
        )?;
        check(vm.accounting_drift() == 0, "drift 0 after 260-slot resume")?;
    }

    // 11. `enter_lua_fixed` clears surplus ignored arguments past `top` so
    // temporary objects passed past `maxstacksize` do not stay rooted.
    {
        let mut vm = Vm::new()?;
        let weak = vm.create_table()?;
        let mt = vm.create_table()?;
        mt.raw_set(&mut vm, "__mode", "v")?;
        weak.set_metatable(&mut vm, Some(&mt))?;
        let buf_lib: Table = vm.globals()?.get(&mut vm, "buffer")?;
        let buf_create: Function = buf_lib.get(&mut vm, "create")?;
        // 0-param, 2-register callee (`top = base + 2`): ignores all passed args.
        let noop = vm.load(
            b"noop_small",
            &v3_chunk(&[], 2, 0, &[insn_abc(op::RETURN, 0, 1, 0)], &[], 0),
        )?;
        // Caller (maxstacksize = 10):
        // r0 = noop, r1 = buf_create, r2 = weak, r3 = 1024
        // r5 = buf_create(1024); weak[1] = r5;
        // call noop(nil, nil, nil, nil, r5) -> r5 is surplus arg at offset 4 (>= callee maxstack 2!)
        // clear r5; return
        let mut k_bytes = vec![crate::bytecode::tag::CONSTANT_NUMBER];
        k_bytes.extend_from_slice(&1024.0f64.to_le_bytes());
        let collect_fn = vm.create_function("do_gc", |ctx, _: ()| {
            ctx.collect();
            Ok(())
        })?;
        let caller = vm.load(
            b"surplus_arg_caller",
            &v3_chunk(
                &[],
                12,
                4,
                &[
                    // params: r0=noop, r1=buf_create, r2=weak, r3=collect_fn
                    insn_abc(op::MOVE, 4, 1, 0),
                    insn_ad(op::LOADK, 5, 0),
                    insn_abc(op::CALL, 4, 2, 2),      // r4 = buffer(1024)
                    insn_abc(op::SETTABLEN, 4, 2, 0), // weak[1] = r4
                    insn_abc(op::MOVE, 9, 4, 0), // r9 = buf (5th arg at offset 4 >= noop maxstack 2)
                    insn_abc(op::LOADNIL, 4, 0, 0),
                    insn_abc(op::MOVE, 4, 0, 0), // r4 = noop
                    insn_abc(op::CALL, 4, 6, 1), // noop(r5..r9) -> r9 must be cleared!
                    insn_abc(op::MOVE, 4, 3, 0), // r4 = collect_fn
                    insn_abc(op::CALL, 4, 1, 1), // collect_fn() while caller is still on stack!
                    insn_abc(op::RETURN, 0, 1, 0),
                ],
                &k_bytes,
                1,
            ),
        )?;
        caller.call::<_, ()>(&mut vm, (&noop, &buf_create, &weak, &collect_fn))?;
        check(
            matches!(weak.raw_get::<_, Value>(&mut vm, 1i64)?, Value::Nil),
            "surplus ignored argument past callee top must be cleared and collectable",
        )?;
    }

    // 12. Fast coroutine resume + yield clears consumed argument slots so an
    // ignored temporary passed to `coroutine.resume` (with `r_nresults == 0`)
    // is not re-rooted when the caller's top is restored.
    {
        let mut vm = Vm::new()?;
        let weak = vm.create_table()?;
        let mt = vm.create_table()?;
        mt.raw_set(&mut vm, "__mode", "v")?;
        weak.set_metatable(&mut vm, Some(&mt))?;
        let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
        let co_create: Function = co_lib.get(&mut vm, "create")?;
        let co_resume: Function = co_lib.get(&mut vm, "resume")?;
        let co_yield: Function = co_lib.get(&mut vm, "yield")?;
        let make_tmp = vm.create_function("make_tmp", {
            let weak = weak.clone();
            move |ctx, _: ()| {
                let tmp = ctx.create_table()?;
                weak.raw_set(ctx, 1i64, &tmp)?;
                Ok(tmp)
            }
        })?;
        let collect_fn = vm.create_function("do_gc_co", |ctx, _: ()| {
            ctx.collect();
            Ok(())
        })?;
        // Coroutine body: `function(yield_fn) yield_fn(1) end` (ignores 2nd arg!).
        let mut k_one = vec![crate::bytecode::tag::CONSTANT_NUMBER];
        k_one.extend_from_slice(&1.0f64.to_le_bytes());
        let co_body = vm.load(
            b"co_ignore_arg",
            &v3_chunk(
                &[],
                4,
                1,
                &[
                    insn_abc(op::MOVE, 1, 0, 0),
                    insn_ad(op::LOADK, 2, 0),
                    insn_abc(op::CALL, 1, 2, 1),
                    insn_abc(op::RETURN, 0, 1, 0),
                ],
                &k_one,
                1,
            ),
        )?;
        let co: crate::Thread = co_create.call(&mut vm, &co_body)?;
        // Inner Lua frame (non-BOUNDARY so `enter_co_yield` fast path runs):
        // params: r0=resume, r1=co, r2=yield_fn, r3=make_tmp, r4=collect_fn
        // r5 = resume, r6 = co, r7 = yield_fn, r8 = make_tmp() -> CALL r5, b=4, c=1 (0 results!)
        // then CALL collect_fn while still in inner frame!
        let inner = vm.load(
            b"co_retain_inner",
            &v3_chunk(
                &[],
                10,
                5,
                &[
                    insn_abc(op::MOVE, 5, 0, 0),
                    insn_abc(op::MOVE, 6, 1, 0),
                    insn_abc(op::MOVE, 7, 2, 0),
                    insn_abc(op::MOVE, 8, 3, 0),
                    insn_abc(op::CALL, 8, 1, 2), // r8 = make_tmp()
                    insn_abc(op::CALL, 5, 4, 1), // resume(co, yield_fn, tmp), discarding results!
                    insn_abc(op::MOVE, 5, 4, 0),
                    insn_abc(op::CALL, 5, 1, 1), // collect_fn() while r8 would be in frame top!
                    insn_abc(op::RETURN, 0, 1, 0),
                ],
                &[],
                0,
            ),
        )?;
        let outer = vm.load(
            b"co_retain_outer",
            &v3_chunk(
                &[],
                8,
                6,
                &[insn_abc(op::CALL, 0, 6, 1), insn_abc(op::RETURN, 0, 1, 0)],
                &[],
                0,
            ),
        )?;
        outer.call::<_, ()>(
            &mut vm,
            (&inner, &co_resume, &co, &co_yield, &make_tmp, &collect_fn),
        )?;
        check(
            matches!(weak.raw_get::<_, Value>(&mut vm, 1i64)?, Value::Nil),
            "consumed resume argument must not stay rooted after fast yield",
        )?;
    }

    // 13. Incompatible trailing element in `table.sort` fails via endpoint check
    // without double-scanning, and `utf8.codes` keeps zero accounting drift.
    {
        let mut vm = Vm::new()?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let sort_fn: Function = table_lib.get(&mut vm, "sort")?;
        let utf8_lib: Table = vm.globals()?.get(&mut vm, "utf8")?;
        let codes_fn: Function = utf8_lib.get(&mut vm, "codes")?;
        let call1 = vm.load(
            b"sort_reject_tail",
            &v3_chunk(
                &[],
                4,
                2,
                &[insn_abc(op::CALL, 0, 2, 1), insn_abc(op::RETURN, 0, 1, 0)],
                &[],
                0,
            ),
        )?;
        let bad = vm.create_table()?;
        for i in 1i64..=16 {
            bad.raw_set(&mut vm, i, i as f64)?;
        }
        bad.raw_set(&mut vm, 17i64, true)?;
        check(
            call1.call::<_, ()>(&mut vm, (&sort_fn, &bad)).is_err(),
            "table.sort with trailing boolean must raise a comparison error",
        )?;
        let retained = vm.create_table()?;
        for i in 1i64..=8 {
            let (iter_fn, _, _): (Function, Value, Value) = codes_fn.call(&mut vm, "abc")?;
            retained.raw_set(&mut vm, i, &iter_fn)?;
        }
        check(
            vm.accounting_drift() == 0,
            "unboxed utf8.codes closures must have zero accounting drift",
        )?;
    }

    // 14. Large `string.format("%s%q", ...)` falls back without spilling,
    // blocked `coroutine.create` leaves zero accounting drift, and
    // `DUPCLOSURE` with >=3 captures materializes its preloaded upvalue slice
    // without allocating.
    {
        let mut vm = Vm::new()?;
        let str_lib: Table = vm.globals()?.get(&mut vm, "string")?;
        let format_fn: Function = str_lib.get(&mut vm, "format")?;
        let call3 = vm.load(
            b"fmt_large_fallback",
            &v3_chunk(
                &[],
                6,
                4,
                &[insn_abc(op::CALL, 0, 4, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        let big = vm.create_string([b'a'; 512])?;
        let res: crate::LuaString = call3.call(&mut vm, (&format_fn, "%s%q", &big, "z"))?;
        let mut expected = vec![b'a'; 512];
        expected.extend_from_slice(b"\"z\"");
        check(
            res.as_bytes(&vm)? == expected.as_slice(),
            "format_fast >256B prefix falls back cleanly to framed format",
        )?;
        let mixed: crate::LuaString =
            call3.call(&mut vm, (&format_fn, "%.2f %q", 12.34f64, "label"))?;
        check(
            mixed.as_bytes(&vm)? == b"12.34 \"label\"",
            "format_fast mixed float + %q falls back cleanly",
        )?;
        let call2 = vm.load(
            b"fmt_float_check",
            &v3_chunk(
                &[],
                5,
                3,
                &[insn_abc(op::CALL, 0, 3, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        for (fmt_s, v, exp) in [
            ("%.2f", 12.34f64, &b"12.34"[..]),
            ("%#.0f", 3.5f64, &b"4."[..]),
            ("%+.2e", 0.0045f64, &b"+4.50e-03"[..]),
            ("%#.2E", 1.2e12f64, &b"1.20E+12"[..]),
            ("%.4g", 12.30f64, &b"12.3"[..]),
            ("%#.4g", 12.30f64, &b"12.30"[..]),
            ("%.3G", 0.0000123f64, &b"1.23E-05"[..]),
            ("%+06.1f", f64::NEG_INFINITY, &b"  -inf"[..]),
            ("%6f", f64::NAN, &b"   nan"[..]),
            ("%6E", f64::NAN, &b"   NAN"[..]),
        ] {
            let got: crate::LuaString = call2.call(&mut vm, (&format_fn, fmt_s, v))?;
            check(
                got.as_bytes(&vm)? == exp,
                "stack-buffered float formatting must match framed format",
            )?;
        }
        let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
        let co_create: Function = co_lib.get(&mut vm, "create")?;
        let body = vm.load(
            b"blocked_co_body",
            &v3_chunk(&[], 2, 0, &[insn_abc(op::RETURN, 0, 1, 0)], &[], 0),
        )?;
        vm.core.heap.set_blocked(true);
        let co_err = co_create.call::<_, Value>(&mut vm, &body).is_err();
        vm.core.heap.set_blocked(false);
        check(
            co_err && vm.accounting_drift() == 0,
            "blocked coroutine.create must fail cleanly with zero drift",
        )?;

        // Two-proto v3 chunk: proto 0 sums 3 upvalues, proto 1 runs
        // `DUPCLOSURE` + 3 `CAPTURE VAL` and calls the resulting closure.
        let insn_ad = |o: u8, a: u8, d: u16| -> u32 {
            u32::from(o) | (u32::from(a) << 8) | (u32::from(d) << 16)
        };
        let p0_code = [
            insn_abc(op::GETUPVAL, 0, 0, 0),
            insn_abc(op::GETUPVAL, 1, 1, 0),
            insn_abc(op::ADD, 0, 0, 1),
            insn_abc(op::GETUPVAL, 1, 2, 0),
            insn_abc(op::ADD, 0, 0, 1),
            insn_abc(op::RETURN, 0, 2, 0),
        ];
        let p1_code = [
            insn_ad(op::DUPCLOSURE, 3, 0),
            insn_abc(op::CAPTURE, 0, 0, 0), // CAPTURE_VAL r0
            insn_abc(op::CAPTURE, 0, 1, 0), // CAPTURE_VAL r1
            insn_abc(op::CAPTURE, 0, 2, 0), // CAPTURE_VAL r2
            insn_abc(op::CALL, 3, 1, 2),
            insn_abc(op::RETURN, 3, 2, 0),
        ];
        let mut dup_chunk = vec![3u8, 0u8, 2u8]; // v3, 0 strings, 2 protos
        // Proto 0: maxstack=2, numparams=0, nups=3, is_vararg=0
        dup_chunk.extend_from_slice(&[2, 0, 3, 0, p0_code.len() as u8]);
        for &w in &p0_code {
            dup_chunk.extend_from_slice(&w.to_le_bytes());
        }
        dup_chunk.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // sizek, sizep, linedefined, debugname, lineinfo, debuginfo
        // Proto 1: maxstack=4, numparams=3, nups=0, is_vararg=0
        dup_chunk.extend_from_slice(&[4, 3, 0, 0, p1_code.len() as u8]);
        for &w in &p1_code {
            dup_chunk.extend_from_slice(&w.to_le_bytes());
        }
        dup_chunk.extend_from_slice(&[1, crate::bytecode::tag::CONSTANT_CLOSURE, 0]); // sizek=1, closure proto 0
        dup_chunk.extend_from_slice(&[0, 0, 0, 0, 0, 1]); // sizep, linedefined, debugname, lineinfo, debuginfo, mainid=1
        let dup_fn = vm.load(b"dupclosure_3ups_zero_alloc", &dup_chunk)?;
        vm.core.heap.set_blocked(true);
        let sum: f64 = dup_fn.call(&mut vm, (10.0f64, 20.0f64, 30.0f64))?;
        let sum2: f64 = dup_fn.call(&mut vm, (10.0f64, 20.0f64, 30.0f64))?;
        vm.core.heap.set_blocked(false);
        check(
            sum == 60.0 && sum2 == 60.0 && vm.accounting_drift() == 0,
            "DUPCLOSURE with >=3 captures must materialize preload without allocating",
        )?;
    }

    Ok(())
}

#[test]
fn fast_native_calls_enforce_max_stack_slots_and_protected_results() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let insn_ad = |o: u8, a: u8, d: i16| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(d as u16) << 16)
    };

    // 1. `table.find`: `wrapper(find_fn, unpack_fn, packed, marker)` has
    //    `numparams = 4, maxstack = 10` (`base = 1`, entry `need = 39`).
    //    It marks `marker[1] = 1`, runs `unpack_fn(packed, 1, 30)` (`need = 31`,
    //    `top = 37`), then invokes `CALL 5, 0, 2` (`callee = 6`, `nargs = 30`,
    //    `need = 57`). Must overflow at `56` and succeed at `57`.
    let find_wrapper_bc = v3_chunk(
        &[],
        10,
        4,
        &[
            insn_ad(op::LOADN, 4, 1),
            insn_abc(op::SETTABLEN, 4, 3, 0), // marker[1] = 1
            insn_abc(op::MOVE, 5, 0, 0),      // find_fn at callee = 1 + 5 = 6
            insn_abc(op::MOVE, 6, 1, 0),      // unpack_fn at callee = 7
            insn_abc(op::MOVE, 7, 2, 0),      // packed
            insn_ad(op::LOADN, 8, 1),         // i = 1
            insn_ad(op::LOADN, 9, 30),        // j = 30
            insn_abc(op::CALL, 6, 4, 0),      // MULTRET: 30 values at r6..r36
            insn_abc(op::CALL, 5, 0, 2),      // need = 6 + 1 + 30 + 20 = 57
            insn_abc(op::RETURN, 5, 2, 0),
        ],
        &[],
        0,
    );
    for (limit, expect_ok) in [(56usize, false), (57usize, true)] {
        let mut vm = Vm::with_limits(Limits {
            max_stack_slots: limit,
            ..Limits::default()
        })?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let find_fn: Function = table_lib.get(&mut vm, "find")?;
        let unpack_fn: Function = table_lib.get(&mut vm, "unpack")?;
        let arr = vm.create_table()?;
        arr.set(&mut vm, 1i64, 42.0f64)?;
        let packed = vm.create_table()?;
        packed.set(&mut vm, 1i64, &arr)?;
        packed.set(&mut vm, 2i64, 42.0f64)?;
        for i in 3..=30i64 {
            packed.set(&mut vm, i, 1.0f64)?;
        }
        let marker = vm.create_table()?;
        let wrapper = vm.load(b"find_limit_wrapper", &find_wrapper_bc)?;
        let res = wrapper.call::<_, f64>(&mut vm, (&find_fn, &unpack_fn, &packed, &marker));
        let reached: Option<f64> = marker.get(&mut vm, 1i64)?;
        check(
            reached == Some(1.0),
            "find wrapper must execute past entry before native CALL",
        )?;
        if expect_ok {
            check(
                res.ok() == Some(1.0),
                "table.find succeeds at exact max_stack_slots = 57",
            )?;
        } else {
            check(
                res.as_ref()
                    .is_err_and(|e| e.to_string().contains("stack overflow")),
                "table.find fast path must raise stack overflow at max_stack_slots = 56",
            )?;
        }
    }

    // 2. `math.random`: `wrapper()` has `numparams = 0, maxstack = 3`
    //    (`base = 1`, entry `need = 24`), writes `marker[1] = 1`, calls 0-arg
    //    host `pair()` at `r2` (`callee = 3`, `need = 24`) returning `(1, 10)`,
    //    then calls `math.random(1, 10)` at `r1` (`callee = 2`, `nargs = 2`,
    //    `need = 25`). Must overflow at `24` and succeed at `25`.
    let rand_k = [
        crate::bytecode::tag::CONSTANT_STRING,
        1,
        crate::bytecode::tag::CONSTANT_STRING,
        2,
        crate::bytecode::tag::CONSTANT_STRING,
        3,
    ];
    let rand_wrapper_bc = v3_chunk(
        &[b"marker", b"rand", b"pair"],
        3,
        0,
        &[
            insn_abc(op::GETGLOBAL, 0, 0, 0),
            0, // aux: k[0] = "marker"
            insn_ad(op::LOADN, 1, 1),
            insn_abc(op::SETTABLEN, 1, 0, 0), // marker[1] = 1
            insn_abc(op::GETGLOBAL, 1, 0, 0),
            1, // aux: k[1] = "rand" at callee = 2
            insn_abc(op::GETGLOBAL, 2, 0, 0),
            2,                           // aux: k[2] = "pair" at callee = 3
            insn_abc(op::CALL, 2, 1, 0), // pair() -> (1, 10) at r2, r3
            insn_abc(op::CALL, 1, 0, 2), // rand(1, 10): need = 2 + 1 + 2 + 20 = 25
            insn_abc(op::RETURN, 1, 2, 0),
        ],
        &rand_k,
        3,
    );
    for (limit, expect_ok) in [(24usize, false), (25usize, true)] {
        let mut vm = Vm::with_limits(Limits {
            max_stack_slots: limit,
            ..Limits::default()
        })?;
        let globals = vm.globals()?;
        let math_lib: Table = globals.get(&mut vm, "math")?;
        let rand_fn: Function = math_lib.get(&mut vm, "random")?;
        let pair_fn = vm.create_function("pair", |_, _: ()| Ok((1.0f64, 10.0f64)))?;
        let marker = vm.create_table()?;
        globals.set(&mut vm, "marker", &marker)?;
        globals.set(&mut vm, "rand", &rand_fn)?;
        globals.set(&mut vm, "pair", &pair_fn)?;
        let wrapper = vm.load(b"rand_limit_wrapper", &rand_wrapper_bc)?;
        let res = wrapper.call::<_, f64>(&mut vm, ());
        let reached: Option<f64> = marker.get(&mut vm, 1i64)?;
        check(
            reached == Some(1.0),
            "rand wrapper must execute past entry before native CALL",
        )?;
        if expect_ok {
            check(
                res.ok().is_some_and(|v| (1.0..=10.0).contains(&v)),
                "math.random succeeds at exact max_stack_slots = 25",
            )?;
        } else {
            check(
                res.as_ref()
                    .is_err_and(|e| e.to_string().contains("stack overflow")),
                "math.random fast path must raise stack overflow at max_stack_slots = 24",
            )?;
        }
    }

    // Fast `table.concat` must check separator length against `max_string_bytes`
    // before inspecting the following element (raising memory error rather than
    // invalid-value error on `{ "a"*2048, false }` with `"-"`).
    {
        let mut vm = Vm::with_limits(Limits {
            max_string_bytes: 2048,
            ..Limits::default()
        })?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let concat_fn: Function = table_lib.get(&mut vm, "concat")?;
        let t = vm.create_table()?;
        let s2048 = vm.create_string(&vec![b'a'; 2048])?;
        t.set(&mut vm, 1i64, &s2048)?;
        t.set(&mut vm, 2i64, false)?;
        let err = concat_fn.call::<_, Value>(&mut vm, (&t, "-"));
        check(
            err.as_ref()
                .is_err_and(|e| e.to_string().contains("not enough memory")),
            "table.concat must check separator limit before validating next element",
        )?;

        // Speculative scratch-buffer check must not trip `memory_exhausted()`
        // when `table.concat({""})` returns an already-interned empty string
        // under blocked allocations.
        let t_empty = vm.create_table()?;
        t_empty.set(&mut vm, 1i64, "")?;
        vm.clear_memory_exhausted();
        vm.core.heap.set_blocked(true);
        let empty_out: crate::LuaString = concat_fn.call(&mut vm, &t_empty)?;
        vm.core.heap.set_blocked(false);
        check(
            empty_out.as_bytes(&vm)?.is_empty() && !vm.memory_exhausted(),
            "table.concat({\"\"}) under blocked alloc must not trip memory_exhausted",
        )?;
    }

    // `pcall` and `xpcall` with fixed result counts `0`, `1`, and `4` (padding
    // missing slots with `nil` while preserving `true` + callee return value).
    {
        let mut vm = Vm::new()?;
        let pcall_fn: Function = vm.globals()?.get(&mut vm, "pcall")?;
        let xpcall_fn: Function = vm.globals()?.get(&mut vm, "xpcall")?;
        let ret_two = vm.load(
            b"ret_two",
            &v3_chunk(&[], 4, 2, &[insn_abc(op::RETURN, 0, 3, 0)], &[], 0),
        )?;
        let handler = vm.load(
            b"err_handler",
            &v3_chunk(&[], 2, 1, &[insn_abc(op::RETURN, 0, 2, 0)], &[], 0),
        )?;

        // c=1 (0 results): `pcall(ret_two, 7, 8)` returns nothing cleanly.
        let run0 = vm.load(
            b"pcall_0res",
            &v3_chunk(
                &[],
                6,
                4,
                &[insn_abc(op::CALL, 0, 4, 1), insn_abc(op::RETURN, 0, 1, 0)],
                &[],
                0,
            ),
        )?;
        run0.call::<_, ()>(&mut vm, (&pcall_fn, &ret_two, 7.0f64, 8.0f64))?;

        // c=2 (1 result): `local ok = xpcall(ret_two, handler, 7, 8)` -> `true`.
        let run1 = vm.load(
            b"xpcall_1res",
            &v3_chunk(
                &[],
                6,
                5,
                &[insn_abc(op::CALL, 0, 5, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        let ok: bool = run1.call(&mut vm, (&xpcall_fn, &ret_two, &handler, 7.0f64, 8.0f64))?;
        check(ok, "xpcall with nresults=1 returns true")?;

        // c=5 (4 results): `true, 7, 8, nil` (1 padded nil).
        let run4 = vm.load(
            b"xpcall_4res",
            &v3_chunk(
                &[],
                8,
                5,
                &[insn_abc(op::CALL, 0, 5, 5), insn_abc(op::RETURN, 0, 5, 0)],
                &[],
                0,
            ),
        )?;
        let (ok4, a, b, c): (bool, f64, f64, Option<f64>) =
            run4.call(&mut vm, (&xpcall_fn, &ret_two, &handler, 7.0f64, 8.0f64))?;
        check(
            ok4 && a == 7.0 && b == 8.0 && c.is_none(),
            "xpcall with nresults=4 returns true, 7, 8, nil",
        )?;

        // `table.find` fast path on a dense array table that also has hash keys
        // (miss and hash-tail hit, from `init = 1` and `init > array.len()`).
        let call_find3 = vm.load(
            b"call_find3",
            &v3_chunk(
                &[],
                6,
                4,
                &[insn_abc(op::CALL, 0, 4, 2), insn_abc(op::RETURN, 0, 2, 0)],
                &[],
                0,
            ),
        )?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let find_fn: Function = table_lib.get(&mut vm, "find")?;
        let mixed = vm.create_table()?;
        for i in 1..=8i64 {
            mixed.set(&mut vm, i, (i * 10) as f64)?;
        }
        mixed.set(&mut vm, "tag", "hash_present")?;
        let miss: Option<f64> = call_find3.call(&mut vm, (&find_fn, &mixed, 999.0f64, 1.0f64))?;
        let hit_arr: Option<f64> = call_find3.call(&mut vm, (&find_fn, &mixed, 80.0f64, 1.0f64))?;
        let miss_after: Option<f64> =
            call_find3.call(&mut vm, (&find_fn, &mixed, 80.0f64, 9.0f64))?;
        check(
            miss.is_none() && hit_arr == Some(8.0) && miss_after.is_none(),
            "table.find handles mixed array+hash tables cleanly",
        )?;
    }

    Ok(())
}

#[test]
fn safepoint_runs_after_protected_and_coroutine_returns() -> TestResult {
    use crate::bytecode::op;
    let insn_abc = |o: u8, a: u8, b: u8, c: u8| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(b) << 16) | (u32::from(c) << 24)
    };
    let insn_ad = |o: u8, a: u8, d: i16| -> u32 {
        u32::from(o) | (u32::from(a) << 8) | (u32::from(d as u16) << 16)
    };

    // Pure-Lua recursion (`maxstack = 16`, 0 heap allocations) that grows the
    // running thread's stack across `n` frames so external stack bytes cross
    // GC memory pressure without hitting any allocating opcode's safepoint.
    // fn recurse(self_fn, n):
    //   if n <= 0 then return 1 end
    //   return self_fn(self_fn, n - 1)
    let mut rec_k = vec![crate::bytecode::tag::CONSTANT_NUMBER];
    rec_k.extend_from_slice(&0.0f64.to_le_bytes());
    rec_k.push(crate::bytecode::tag::CONSTANT_NUMBER);
    rec_k.extend_from_slice(&1.0f64.to_le_bytes());
    let recurse_bc = v3_chunk(
        &[],
        16,
        2,
        &[
            insn_ad(op::LOADK, 2, 0),      // r2 = 0
            insn_ad(op::JUMPIFLE, 1, 5),   // if r1 <= r2 goto base_case (pc + 1 + 5 = 7)
            2,                             // aux: r2
            insn_abc(op::MOVE, 3, 0, 0),   // r3 = self_fn
            insn_abc(op::MOVE, 4, 0, 0),   // r4 = self_fn
            insn_abc(op::SUBK, 5, 1, 1),   // r5 = n - 1
            insn_abc(op::CALL, 3, 3, 2),   // r3 = self_fn(self_fn, n - 1)
            insn_abc(op::RETURN, 3, 2, 0), // return r3
            insn_ad(op::LOADK, 2, 1),      // base_case (pc 8): r2 = 1
            insn_abc(op::RETURN, 2, 2, 0),
        ],
        &rec_k,
        2,
    );
    let handler_bc = v3_chunk(&[], 2, 1, &[insn_abc(op::RETURN, 0, 2, 0)], &[], 0);

    // 1. `pcall(recurse, recurse, 100)` followed immediately by a 64 KiB `NEWTABLE`.
    {
        let mut vm = Vm::new()?;
        let pcall_fn: Function = vm.globals()?.get(&mut vm, "pcall")?;
        let recurse = vm.load(b"rec_pcall", &recurse_bc)?;
        // driver(pcall_fn, recurse):
        //   pcall_fn(recurse, recurse, 100)
        //   local t = NEWTABLE(4096, 0) -- 64 KiB
        //   return 1
        let driver = vm.load(
            b"drv_pcall",
            &v3_chunk(
                &[],
                8,
                2,
                &[
                    insn_abc(op::MOVE, 2, 0, 0),
                    insn_abc(op::MOVE, 3, 1, 0),
                    insn_abc(op::MOVE, 4, 1, 0),
                    insn_ad(op::LOADN, 5, 100),
                    insn_abc(op::CALL, 2, 4, 2),
                    insn_abc(op::NEWTABLE, 6, 0, 0),
                    4096, // aux: 4096 array slots = 64 KiB
                    insn_ad(op::LOADN, 7, 1),
                    insn_abc(op::RETURN, 7, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        // Drop a 48 KiB garbage table (below 64 KiB pressure threshold for
        // `live + 128 KiB` limit; stack growth inside `pcall` pushes `used`
        // over pressure, and the safepoint on `pcall` return collects it).
        check(
            vm.core.heap.new_table(3072, 0).is_ok(),
            "allocate 48 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let res: f64 = driver.call(&mut vm, (&pcall_fn, &recurse))?;
        check(
            res == 1.0,
            "safepoint after pcall must collect garbage before next allocation",
        )?;
    }

    // 2. `xpcall(recurse, handler, recurse, 100)` followed by a 64 KiB `NEWTABLE`.
    {
        let mut vm = Vm::new()?;
        let xpcall_fn: Function = vm.globals()?.get(&mut vm, "xpcall")?;
        let recurse = vm.load(b"rec_xpcall", &recurse_bc)?;
        let handler = vm.load(b"hdl_xpcall", &handler_bc)?;
        let driver = vm.load(
            b"drv_xpcall",
            &v3_chunk(
                &[],
                10,
                3,
                &[
                    insn_abc(op::MOVE, 3, 0, 0), // xpcall
                    insn_abc(op::MOVE, 4, 1, 0), // recurse
                    insn_abc(op::MOVE, 5, 2, 0), // handler
                    insn_abc(op::MOVE, 6, 1, 0), // recurse
                    insn_ad(op::LOADN, 7, 100),  // 100
                    insn_abc(op::CALL, 3, 5, 2),
                    insn_abc(op::NEWTABLE, 8, 0, 0),
                    4096, // 64 KiB
                    insn_ad(op::LOADN, 9, 1),
                    insn_abc(op::RETURN, 9, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        check(
            vm.core.heap.new_table(3072, 0).is_ok(),
            "allocate 48 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let res: f64 = driver.call(&mut vm, (&xpcall_fn, &recurse, &handler))?;
        check(
            res == 1.0,
            "safepoint after xpcall must collect garbage before next allocation",
        )?;
    }

    // 3. Fast `coroutine.yield` (`enter_co_yield`) after stack growth inside
    //    the coroutine, followed by a 64 KiB `NEWTABLE` on the resumer.
    {
        let mut vm = Vm::new()?;
        let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
        let co_create: Function = co_lib.get(&mut vm, "create")?;
        let co_resume: Function = co_lib.get(&mut vm, "resume")?;
        let co_yield: Function = co_lib.get(&mut vm, "yield")?;
        let recurse = vm.load(b"rec_yield", &recurse_bc)?;
        // co_body(recurse, yield_fn):
        //   recurse(recurse, 100)
        //   yield_fn(1)
        let co_body = vm.load(
            b"co_yield_body",
            &v3_chunk(
                &[],
                8,
                2,
                &[
                    insn_abc(op::MOVE, 2, 0, 0),
                    insn_abc(op::MOVE, 3, 0, 0),
                    insn_ad(op::LOADN, 4, 100),
                    insn_abc(op::CALL, 2, 3, 2),
                    insn_abc(op::MOVE, 2, 1, 0),
                    insn_ad(op::LOADN, 3, 1),
                    insn_abc(op::CALL, 2, 2, 1),
                    insn_abc(op::RETURN, 0, 1, 0),
                ],
                &[],
                0,
            ),
        )?;
        let co: Value = co_create.call(&mut vm, &co_body)?;
        // driver(resume_fn, co, recurse, yield_fn):
        //   resume_fn(co, recurse, yield_fn)
        //   local t = NEWTABLE(4096, 0) -- 64 KiB
        //   return 1
        let driver = vm.load(
            b"drv_yield",
            &v3_chunk(
                &[],
                10,
                4,
                &[
                    insn_abc(op::MOVE, 4, 0, 0),
                    insn_abc(op::MOVE, 5, 1, 0),
                    insn_abc(op::MOVE, 6, 2, 0),
                    insn_abc(op::MOVE, 7, 3, 0),
                    insn_abc(op::CALL, 4, 4, 2),
                    insn_abc(op::NEWTABLE, 8, 0, 0),
                    4096, // 64 KiB
                    insn_ad(op::LOADN, 9, 1),
                    insn_abc(op::RETURN, 9, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        check(
            vm.core.heap.new_table(3072, 0).is_ok(),
            "allocate 48 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let res: f64 = driver.call(&mut vm, (&co_resume, &co, &recurse, &co_yield))?;
        check(
            res == 1.0,
            "safepoint after fast coroutine.yield must collect garbage before next allocation",
        )?;
    }

    // 4. Coroutine finish (`finish_thread_step`) returning to `coroutine.resume`,
    //    followed immediately by a 64 KiB `NEWTABLE` on the resumer.
    {
        let mut vm = Vm::new()?;
        let co_lib: Table = vm.globals()?.get(&mut vm, "coroutine")?;
        let co_create: Function = co_lib.get(&mut vm, "create")?;
        let co_resume: Function = co_lib.get(&mut vm, "resume")?;
        let recurse = vm.load(b"rec_finish", &recurse_bc)?;
        let co_body = vm.load(
            b"co_finish_body",
            &v3_chunk(
                &[],
                6,
                1,
                &[
                    insn_abc(op::MOVE, 1, 0, 0),
                    insn_abc(op::MOVE, 2, 0, 0),
                    insn_ad(op::LOADN, 3, 20),
                    insn_abc(op::CALL, 1, 3, 2),
                    insn_abc(op::RETURN, 1, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let co: Value = co_create.call(&mut vm, &co_body)?;
        let driver = vm.load(
            b"drv_finish",
            &v3_chunk(
                &[],
                8,
                3,
                &[
                    insn_abc(op::MOVE, 3, 0, 0),
                    insn_abc(op::MOVE, 4, 1, 0),
                    insn_abc(op::MOVE, 5, 2, 0),
                    insn_abc(op::CALL, 3, 3, 2),
                    insn_abc(op::NEWTABLE, 6, 0, 0),
                    4096, // 64 KiB
                    insn_ad(op::LOADN, 7, 1),
                    insn_abc(op::RETURN, 7, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        // 56 KiB garbage table crosses pressure (`56 > 50`) for a `live + 100 KiB`
        // limit; `finish_thread_step` must run its safepoint so the 64 KiB
        // allocation fits (`64 <= 100`) instead of overflowing (`56 + 64 > 100`).
        check(
            vm.core.heap.new_table(3584, 0).is_ok(),
            "allocate 56 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(100 * 1024)));
        let res: f64 = driver.call(&mut vm, (&co_resume, &co, &recurse))?;
        check(
            res == 1.0,
            "safepoint after coroutine finish must collect garbage before next allocation",
        )?;
    }

    // 5. Fast inline `table.find` after Lua stack growth pushes `used` past
    //    GC pressure, followed immediately by a 64 KiB `NEWTABLE`.
    {
        let mut vm = Vm::new()?;
        let table_lib: Table = vm.globals()?.get(&mut vm, "table")?;
        let find_fn: Function = table_lib.get(&mut vm, "find")?;
        let arr = vm.create_table()?;
        arr.set(&mut vm, 1i64, 42.0f64)?;
        let recurse = vm.load(b"rec_find", &recurse_bc)?;
        // driver(recurse, find_fn, arr):
        //   recurse(recurse, 100)
        //   find_fn(arr, 42)
        //   local t = NEWTABLE(4096, 0) -- 64 KiB
        //   return 1
        let driver = vm.load(
            b"drv_find",
            &v3_chunk(
                &[],
                10,
                3,
                &[
                    insn_abc(op::MOVE, 3, 0, 0),
                    insn_abc(op::MOVE, 4, 0, 0),
                    insn_ad(op::LOADN, 5, 100),
                    insn_abc(op::CALL, 3, 3, 2),
                    insn_abc(op::MOVE, 3, 1, 0),
                    insn_abc(op::MOVE, 4, 2, 0),
                    insn_ad(op::LOADN, 5, 42),
                    insn_abc(op::CALL, 3, 3, 2),
                    insn_abc(op::NEWTABLE, 6, 0, 0),
                    4096, // 64 KiB
                    insn_ad(op::LOADN, 7, 1),
                    insn_abc(op::RETURN, 7, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        check(
            vm.core.heap.new_table(3072, 0).is_ok(),
            "allocate 48 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let res: f64 = driver.call(&mut vm, (&recurse, &find_fn, &arr))?;
        check(
            res == 1.0,
            "safepoint after fast table.find must collect garbage before next allocation",
        )?;
    }

    // 6. Fast inline `FASTCALL2K` `table.insert(arr, 17)` into spare array
    //    capacity after Lua stack growth pushes `used` past GC pressure,
    //    followed immediately by a 64 KiB `NEWTABLE`.
    {
        let mut vm = Vm::new()?;
        vm.sandbox()?;
        let arr = vm.create_table()?;
        // Grow `arr` to 4 array slots with 3 live entries so slot index 3 is
        // spare capacity (`len() == 3 < array().len() == 4`).
        arr.set(&mut vm, 1i64, 10.0f64)?;
        arr.set(&mut vm, 2i64, 20.0f64)?;
        arr.set(&mut vm, 3i64, 30.0f64)?;
        let recurse = vm.load(b"rec_insert", &recurse_bc)?;
        let mut ins_k = vec![crate::bytecode::tag::CONSTANT_NUMBER];
        ins_k.extend_from_slice(&17.0f64.to_le_bytes());
        // driver(recurse, arr):
        //   recurse(recurse, 100)
        //   FASTCALL2K 52 (table.insert), b=r1 (arr), c=1, aux=k0 (17)
        //   CALL r2 (nil, skipped by fastcall), 2 args, 0 results
        //   local t = NEWTABLE(4096, 0) -- 64 KiB
        //   return 1
        let driver = vm.load(
            b"drv_insert",
            &v3_chunk(
                &[],
                8,
                2,
                &[
                    insn_abc(op::MOVE, 2, 0, 0),
                    insn_abc(op::MOVE, 3, 0, 0),
                    insn_ad(op::LOADN, 4, 100),
                    insn_abc(op::CALL, 2, 3, 2),
                    insn_abc(op::LOADNIL, 2, 0, 0),
                    insn_abc(op::FASTCALL2K, 52, 1, 1),
                    0, // aux: constant 0 (17.0)
                    insn_abc(op::CALL, 2, 3, 1),
                    insn_abc(op::NEWTABLE, 5, 0, 0),
                    4096, // 64 KiB
                    insn_ad(op::LOADN, 6, 1),
                    insn_abc(op::RETURN, 6, 2, 0),
                ],
                &ins_k,
                1,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        check(
            vm.core.heap.new_table(3072, 0).is_ok(),
            "allocate 48 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let res: f64 = driver.call(&mut vm, (&recurse, &arr))?;
        let fourth: Option<f64> = arr.get(&mut vm, 4i64)?;
        let fifth: Option<f64> = arr.get(&mut vm, 5i64)?;
        check(
            res == 1.0 && fourth == Some(17.0) && fifth.is_none(),
            "safepoint after inline FASTCALL2K table.insert must collect garbage and insert once",
        )?;
    }

    // 7. Fast inline `FASTCALL1` `tostring(true)` after Lua stack growth pushes
    //    `used` past GC pressure, followed immediately by a 64 KiB `NEWTABLE`.
    {
        let mut vm = Vm::new()?;
        vm.sandbox()?;
        let recurse = vm.load(b"rec_tostring", &recurse_bc)?;
        // driver(recurse):
        //   recurse(recurse, 100)
        //   r1 = true
        //   FASTCALL1 63 (tostring), b=r1, c=0
        //   CALL r2 (nil, skipped by fastcall), 1 arg, 1 result
        //   local t = NEWTABLE(4096, 0) -- 64 KiB
        //   return r2
        let driver = vm.load(
            b"drv_tostring",
            &v3_chunk(
                &[],
                8,
                1,
                &[
                    insn_abc(op::MOVE, 2, 0, 0),
                    insn_abc(op::MOVE, 3, 0, 0),
                    insn_ad(op::LOADN, 4, 100),
                    insn_abc(op::CALL, 2, 3, 2),
                    insn_abc(op::LOADB, 1, 1, 0),
                    insn_abc(op::LOADNIL, 2, 0, 0),
                    insn_abc(op::FASTCALL1, 63, 1, 0),
                    insn_abc(op::CALL, 2, 2, 2),
                    insn_abc(op::NEWTABLE, 5, 0, 0),
                    4096, // 64 KiB
                    insn_abc(op::RETURN, 2, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        check(
            vm.core.heap.new_table(3072, 0).is_ok(),
            "allocate 48 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let res: crate::LuaString = driver.call(&mut vm, &recurse)?;
        check(
            res.as_bytes(&vm)? == b"true",
            "safepoint after inline FASTCALL1 tostring must collect garbage before next allocation",
        )?;
    }

    // Inline pending continuations stay compact without heap-boxing per call.
    check(
        std::mem::size_of::<crate::interp::Finish>() <= 32
            && std::mem::size_of::<crate::call::HostCont>() <= 48
            && std::mem::size_of::<crate::frames::Pending>() <= 88,
        "Finish, HostCont, and Pending must remain compact and inline",
    )?;

    // 8. Successful `xpcall` with 0 or 1 requested results (and multret with
    //    0 callee results) must release its unused handler slot (`func + 1`)
    //    before the return safepoint so a weakly referenced handler is collected
    //    under GC pressure.
    let recurse_void_bc = v3_chunk(
        &[],
        8,
        1,
        &[
            insn_abc(op::MOVE, 1, 0, 0),
            insn_abc(op::MOVE, 2, 0, 0),
            insn_ad(op::LOADN, 3, 100),
            insn_abc(op::CALL, 1, 3, 2),
            insn_abc(op::RETURN, 0, 1, 0),
        ],
        &[],
        0,
    );
    for (nres_byte, multret_void) in [(1u8, false), (2u8, false), (0u8, true)] {
        let mut vm = Vm::new()?;
        let xpcall_fn: Function = vm.globals()?.get(&mut vm, "xpcall")?;
        let recurse = vm.load(b"rec_xpcall_weak", &recurse_bc)?;
        let body = if multret_void {
            vm.load(b"rec_xpcall_void", &recurse_void_bc)?
        } else {
            vm.load(b"rec_xpcall_body", &recurse_bc)?
        };
        let weak = vm.create_table()?;
        let weak_mt = vm.create_table()?;
        weak_mt.set(&mut vm, "__mode", "v")?;
        weak.set_metatable(&mut vm, Some(&weak_mt))?;
        let box_t = vm.create_table()?;
        {
            let handler_fn = vm.load(b"tmp_handler", &handler_bc)?;
            weak.set(&mut vm, 1i64, &handler_fn)?;
            box_t.set(&mut vm, 1i64, &handler_fn)?;
        }
        let call_args: u8 = if multret_void { 4 } else { 5 };
        let driver = vm.load(
            b"drv_xpcall_weak_handler",
            &v3_chunk(
                &[],
                10,
                5,
                &[
                    // r0=xpcall, r1=body, r2=recurse, r3=box_t, r4=weak
                    insn_abc(op::MOVE, 5, 0, 0),      // r5 = xpcall
                    insn_abc(op::MOVE, 6, 1, 0),      // r6 = body
                    insn_abc(op::GETTABLEN, 7, 3, 0), // r7 = box_t[1] (handler)
                    insn_abc(op::LOADNIL, 8, 0, 0),   // r8 = nil
                    insn_abc(op::SETTABLEN, 8, 3, 0), // box_t[1] = nil
                    insn_abc(op::MOVE, 8, 2, 0),      // r8 = recurse
                    insn_ad(op::LOADN, 9, 100),       // r9 = 100 (used when !multret_void)
                    insn_abc(op::CALL, 5, call_args, nres_byte),
                    insn_abc(op::GETTABLEN, 8, 4, 0), // r8 = weak[1]
                    insn_abc(op::RETURN, 8, 2, 0),
                ],
                &[],
                0,
            ),
        )?;
        let _ = vm.full_gc();
        let live = vm.used_memory();
        // 56 KiB garbage table stays below the 64 KiB pressure threshold for
        // `live + 128 KiB`; stack growth inside `xpcall` pushes `used` past
        // pressure so `pcall_returned`'s safepoint runs a full collection.
        check(
            vm.core.heap.new_table(3584, 0).is_ok(),
            "allocate 56 KiB temporary garbage table",
        )?;
        vm.set_memory_limit(Some(live.saturating_add(128 * 1024)));
        let remaining: Value =
            driver.call(&mut vm, (&xpcall_fn, &body, &recurse, &box_t, &weak))?;
        check(
            remaining.is_nil() && vm.used_memory() < live.saturating_add(48 * 1024),
            "unused xpcall handler slot must be cleared before return safepoint",
        )?;
    }

    Ok(())
}
