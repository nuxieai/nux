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
