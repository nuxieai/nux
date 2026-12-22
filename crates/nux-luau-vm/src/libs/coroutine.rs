//! The coroutine library (C++ `lcorolib.cpp`), phase 2 lane 4: `create`,
//! `resume`, `yield`, `status`, `wrap`, `running`, `isyieldable`, `close`.
//!
//! `resume` and `wrap`'s function request the switch (`Core::request_resume`)
//! and finish in a continuation when the coroutine yields, returns or dies;
//! `yield` requests the switch back. Nothing recurses on the Rust stack, so
//! coroutines nest as deep as `Limits::max_c_calls` allows, as in C++.

use crate::call::{Outcome, Resume};
use crate::error::{ErrorKind, Throw, VmErr, VmResult};
use crate::native::{Args, NativeFn, plain};
use crate::thread::{CoStatus, ThreadId, ThreadStatus};
use crate::value::Value;
use crate::vm::Core;

pub(crate) fn open(vm: &mut Core) -> VmResult<()> {
    let t = vm.open_lib(
        "coroutine",
        // C++ `co_funcs` order, with `resume` set after them as C++ does
        // (docs/luau-safe-vm-pairs-order.md, 3.3 item 8).
        &[
            ("create", plain(create)),
            ("running", plain(running)),
            ("status", plain(status)),
            ("wrap", plain(wrap)),
            ("yield", NativeFn::CoYield(yield_)),
            ("isyieldable", plain(isyieldable)),
            ("close", plain(close)),
        ],
    )?;
    vm.register_builtins(t, &[("resume", NativeFn::CoResume(resume))])
}

fn check_thread(vm: &mut Core, args: Args, n: usize) -> VmResult<ThreadId> {
    match vm.arg(args, n) {
        Some(Value::Thread(id)) => Ok(id),
        _ => Err(vm.arg_type_error(args, n, "thread")),
    }
}

fn create(vm: &mut Core, args: Args) -> VmResult<usize> {
    let f = match vm.arg(args, 1) {
        Some(f @ Value::Function(_)) => f,
        _ => return Err(vm.arg_type_error(args, 1, "function")),
    };
    let co = vm.new_coroutine(f)?;
    vm.ret(&[Value::Thread(co)])
}

fn running(vm: &mut Core, _: Args) -> VmResult<usize> {
    // The main thread is not a coroutine.
    let v = if vm.current == vm.main_thread {
        Value::Nil
    } else {
        Value::Thread(vm.current)
    };
    vm.ret(&[v])
}

fn status(vm: &mut Core, args: Args) -> VmResult<usize> {
    let co = check_thread(vm, args, 1)?;
    let name = vm.co_status(co).name();
    vm.ret_str(name.as_bytes())
}

fn isyieldable(vm: &mut Core, _: Args) -> VmResult<usize> {
    let yes = vm.yieldable();
    vm.ret(&[Value::Boolean(yes)])
}

fn yield_(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    if !vm.yieldable() {
        return Err(vm.runtime_error("attempt to yield across metamethod/C-call boundary"));
    }
    vm.request_yield(args.nargs)
}

/// C++ `auxresume` up to the switch: the `nargs` values at `first` go to
/// `co`. `Err` is the message of a coroutine that cannot be resumed.
fn aux_resume(
    vm: &mut Resume<'_>,
    co: ThreadId,
    first: usize,
    nargs: usize,
    wrap: bool,
) -> VmResult<Result<usize, Throw>> {
    let status = vm.co_status(co);
    if status != CoStatus::Suspended {
        let message = format!("cannot resume {} coroutine", status.name());
        let err = vm.throw_string(message.as_bytes(), ErrorKind::Runtime);
        let throw = vm.take_throw(err);
        return Ok(Err(throw));
    }
    // The arguments move to `co`, so its results land where they were.
    let cont = ResumeCont { at: first, wrap };
    vm.request_resume(co, first, nargs, cont).map(Ok)
}

/// `coroutine.resume`, for `Thread::resume` from the host (embed.rs).
pub(crate) fn resume_builtin(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    resume(vm, args)
}

fn resume(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    let co = check_thread(vm, args, 1)?;
    let first = args.base.saturating_add(1);
    match aux_resume(vm, co, first, args.nargs.saturating_sub(1), false)? {
        Ok(n) => Ok(n),
        Err(throw) => resume_failed(vm, throw),
    }
}

/// `coroutine.resume`'s `false, message`.
fn resume_failed(vm: &mut Core, throw: Throw) -> VmResult<usize> {
    vm.ret(&[Value::Boolean(false), throw.value])
}

fn wrap(vm: &mut Core, args: Args) -> VmResult<usize> {
    let f = match vm.arg(args, 1) {
        Some(f @ Value::Function(_)) => f,
        _ => return Err(vm.arg_type_error(args, 1, "function")),
    };
    let co = vm.new_coroutine(f)?;
    // The thread is rooted by the closure from here on; until then it is
    // only in a local, and nothing below collects.
    let wrapped = vm.new_builtin("wrap", NativeFn::CoWrap(wrapped), &[Value::Thread(co)])?;
    vm.ret(&[wrapped])
}

/// The function `coroutine.wrap` returns (C++ `auxwrapy`).
fn wrapped(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    let Value::Thread(co) = vm.builtin_upval(0) else {
        return Err(vm.runtime_error("internal error: wrap without a thread"));
    };
    match aux_resume(vm, co, args.base, args.nargs, true)? {
        Ok(n) => Ok(n),
        Err(throw) => Err(wrap_error(vm, throw)),
    }
}

/// C++ `auxwrapfinish`: a string (or number) error gets the caller's
/// position.
fn wrap_error(vm: &mut Core, throw: Throw) -> VmErr {
    let message = match throw.value {
        Value::String(_) | Value::Number(_) => throw.value,
        _ => return vm.raise_throw(throw),
    };
    let mut text = vm.where_prefix(1);
    match vm.coerce_to_str(message) {
        Ok(Some(id)) => text.extend_from_slice(vm.heap.str_bytes(id)),
        Ok(None) => {}
        Err(err) => return err,
    }
    vm.throw_string(&text, ErrorKind::Runtime)
}

/// `resume` or a wrap function after the coroutine yielded, returned or
/// died; its values are from `at` up.
pub(crate) struct ResumeCont {
    at: usize,
    wrap: bool,
}

impl ResumeCont {
    #[inline]
    pub(crate) fn new(at: usize, wrap: bool) -> ResumeCont {
        ResumeCont { at, wrap }
    }

    /// Where the values land, and whether this is a wrap function's.
    pub(crate) fn parts(&self) -> (usize, bool) {
        (self.at, self.wrap)
    }

    pub(crate) fn resume(self, vm: &mut Resume<'_>, _: Args, outcome: Outcome) -> VmResult<usize> {
        match outcome {
            Outcome::Ok => {
                let n = vm.exec.top.saturating_sub(self.at);
                if self.wrap {
                    return Ok(n);
                }
                let top = vm.exec.top;
                vm.ensure_stack(top.saturating_add(1))?;
                vm.copy_slots(self.at, self.at.saturating_add(1), n);
                vm.set(self.at, Value::Boolean(true));
                vm.exec.top = self.at.saturating_add(n).saturating_add(1);
                Ok(n.saturating_add(1))
            }
            Outcome::Err(throw) => {
                vm.exec.top = self.at;
                if self.wrap {
                    Err(wrap_error(vm, throw))
                } else {
                    resume_failed(vm, throw)
                }
            }
        }
    }
}

fn close(vm: &mut Core, args: Args) -> VmResult<usize> {
    let co = check_thread(vm, args, 1)?;
    let status = vm.co_status(co);
    if matches!(status, CoStatus::Running | CoStatus::Normal) {
        return Err(vm.lib_error(format!("cannot close {} coroutine", status.name())));
    }
    let failed = match vm.heap.thread(co).status {
        ThreadStatus::Failed(kind) => Some((kind, vm.heap.thread(co).error)),
        _ => None,
    };
    vm.reset_thread(co);
    match failed {
        None => vm.ret(&[Value::Boolean(true)]),
        Some((ErrorKind::Memory, _)) => {
            let v = Value::String(vm.heap.intern(b"not enough memory")?);
            vm.ret(&[Value::Boolean(false), v])
        }
        Some((ErrorKind::ErrorHandler, _)) => {
            let v = Value::String(vm.heap.intern(b"error in error handling")?);
            vm.ret(&[Value::Boolean(false), v])
        }
        Some((_, error)) => vm.ret(&[Value::Boolean(false), error]),
    }
}
