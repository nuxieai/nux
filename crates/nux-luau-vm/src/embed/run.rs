//! The lane-6 API's run entry points ([`Vm::run`], [`Vm::start`],
//! [`Vm::resume`]) and the plain-data view of values they return
//! ([`HostValue`]), plus `HostCtx`'s argument and collector helpers.
//!
//! The host never holds an object reference through this view: values
//! cross as [`HostValue`], copied out of the VM; objects show only their
//! type name. A host function sees its arguments through [`HostCtx`], whose
//! slots are on the VM stack and therefore rooted (D2). The handle API
//! (`embed/mod.rs`, `handle.rs`) holds objects across calls; [`HostCtx`]
//! derefs to the [`Vm`], so every handle operation works inside a
//! callback.

use std::rc::Rc;

use super::HostCtx;
use super::compat::{
    Compat, CompatCore, CompatDriver, HostCallable, HostFn, Vm, compat_host_safepoint,
};
use crate::call::{CallMode, Exit, Saved};
use crate::error::{Error, ErrorKind, LoadError, VmErr};
use crate::heap::{CollectStats, Function};
use crate::host::{GcTune, HostError};
use crate::hosted::{
    LoanFamily, VmDriver, call_value_dyn, execute_from_dyn, reborrow, tostring_value_dyn,
};
use crate::limits::Limits;
use crate::native::Args;
use crate::thread::ThreadStatus;
use crate::value::Value;
use crate::vm::{Core, MULTRET, Tm};

/// Where a chunk run with [`Vm::start`] or [`Vm::resume`] stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    /// It returned these values.
    Finished(Vec<HostValue>),
    /// It yielded these values; [`Vm::resume`] continues it.
    Yielded(Vec<HostValue>),
}

/// A value copied out of the VM.
#[derive(Clone, Debug, PartialEq)]
pub enum HostValue {
    Nil,
    Boolean(bool),
    Number(f64),
    Vector([f32; 3]),
    String(Vec<u8>),
    /// A table, function or other object, by type name only.
    Object(&'static str),
}

impl HostValue {
    /// The Luau type name.
    pub fn type_name(&self) -> &'static str {
        match self {
            HostValue::Nil => "nil",
            HostValue::Boolean(_) => "boolean",
            HostValue::Number(_) => "number",
            HostValue::Vector(_) => "vector",
            HostValue::String(_) => "string",
            HostValue::Object(name) => name,
        }
    }
}

impl<L: LoanFamily> HostCtx<'_, L> {
    /// The number of arguments.
    pub fn arg_count(&self) -> usize {
        self.args.nargs
    }

    /// Argument `n` (1-based) copied out; `None` when it was not passed.
    pub fn arg(&self, n: usize) -> Option<HostValue> {
        self.vm.arg(self.args, n).map(|v| self.vm.host_value(v))
    }

    /// `luaL_checklstring`: a string or number argument as bytes.
    pub fn check_string(&mut self, n: usize) -> Result<Vec<u8>, HostError> {
        match self.vm.check_string(self.args, n) {
            Ok(id) => Ok(self.vm.heap.str_bytes(id).to_vec()),
            Err(t) => Err(self.throw(t)),
        }
    }

    /// `luaL_optlstring` without a default: `None` for nil or absent.
    pub fn opt_string(&mut self, n: usize) -> Result<Option<Vec<u8>>, HostError> {
        match self.vm.opt_string(self.args, n) {
            Ok(id) => Ok(id.map(|id| self.vm.heap.str_bytes(id).to_vec())),
            Err(t) => Err(self.throw(t)),
        }
    }

    /// `luaL_optinteger`.
    pub fn opt_integer(&mut self, n: usize, default: i32) -> Result<i32, HostError> {
        self.vm
            .opt_integer(self.args, n, default)
            .map_err(|t| self.throw(t))
    }

    /// `luaL_tolstring`: argument `n` rendered as `tostring` would.
    ///
    /// A failing `__tostring` is unwound before its error is returned, as
    /// `pcall` unwinds, so a host function that handles the error and
    /// returns normally leaves the VM as it found it.
    #[inline]
    pub fn tostring_value(&mut self, n: usize) -> Result<Vec<u8>, HostError> {
        let args = self.args;
        let loan = reborrow::<Compat<L>>(&mut self.loan);
        let mut drv = self.vm.driver(loan);
        ctx_tostring_value_dyn(&mut drv, args, n)
    }

    /// `luaL_tolstring` for raising a `luaL_error` formatted as
    /// `<where><prefix><tostring(arg n)><suffix>`.
    ///
    /// Checks `string_limit` and the VM heap memory budget for the full message
    /// before copying the key bytes out of the VM heap so oversized keys or
    /// `__tostring` results fail with the VM's memory error without allocating
    /// unbounded host copies.
    #[inline]
    pub fn tostring_value_error(&mut self, n: usize, prefix: &str, suffix: &str) -> HostError {
        let args = self.args;
        let loan = reborrow::<Compat<L>>(&mut self.loan);
        let mut drv = self.vm.driver(loan);
        ctx_tostring_value_error_dyn(&mut drv, args, n, prefix, suffix)
    }

    /// Pushes a copy of argument `n` (objects included).
    pub fn push_arg(&mut self, n: usize) -> Result<(), HostError> {
        let v = self.vm.arg_or_nil(self.args, n);
        self.vm.push(v).map_err(|t| self.throw(t))
    }

    /// Loads a bytecode chunk into the running thread's global environment
    /// and pushes the function (C++ `luau_load` with `env` 0). A rejected
    /// chunk is returned as `Ok(Err(..))` and pushes nothing.
    #[inline]
    pub fn load(
        &mut self,
        chunk_name: &[u8],
        bytecode: &[u8],
    ) -> Result<Result<(), LoadError>, HostError> {
        ctx_load_core(&mut self.vm.core, chunk_name, bytecode)
    }

    /// A full collection. Destructors of what it freed have run when it
    /// returns, as with [`Vm::collect`].
    pub fn collect(&mut self) -> CollectStats {
        self.vm.drain_freed();
        let stats = self.vm.full_gc();
        self.vm.drain_freed();
        stats
    }

    /// Approximate heap bytes in use.
    pub fn memory_bytes(&self) -> usize {
        self.vm.heap.total_bytes()
    }

    /// Stops or restarts automatic collection.
    pub fn set_gc_running(&mut self, running: bool) {
        self.vm.set_gc_running(running);
    }

    pub fn gc_running(&self) -> bool {
        self.vm.gc_running()
    }

    /// `lua_gc(LUA_GCSTEP, kb)`: about `kb` KiB worth of collector work;
    /// true when a cycle finished.
    pub fn gc_step(&mut self, kb: i32) -> bool {
        self.vm.drain_freed();
        let finished = self.vm.gc_step(kb);
        self.vm.drain_freed();
        finished
    }

    /// `lua_gc(LUA_GCSETGOAL / SETSTEPMUL / SETSTEPSIZE, value)`: sets the
    /// heap goal (percent), step multiplier (percent) or step size (KiB)
    /// and returns the previous value.
    pub fn gc_tune(&mut self, option: GcTune, value: i32) -> i32 {
        self.vm.gc_tune(option, value)
    }

    /// While `blocked`, every allocation fails with the memory error. Test
    /// hook (the conformance harness's `setblockallocations`).
    pub fn set_block_allocations(&mut self, blocked: bool) {
        self.vm.heap.set_blocked(blocked);
    }
}

impl Vm {
    /// A VM with default limits and the libraries opened.
    pub fn new() -> Result<Vm, Error> {
        Vm::with_limits(Limits::default())
    }

    /// A VM with the given limits and the libraries opened.
    pub fn with_limits(limits: Limits) -> Result<Vm, Error> {
        Vm::lending(limits)
    }
}

impl<L: LoanFamily> Vm<L> {
    /// A VM with the given limits and the libraries opened, whose calls
    /// can lend what `L` names ([`Function::call_lent`](super::Function::call_lent)).
    pub fn lending(limits: Limits) -> Result<Vm<L>, Error> {
        let core = Core::with_limits_bare(limits).map_err(|_| Error::Lua {
            kind: ErrorKind::Memory,
            message: b"not enough memory".to_vec(),
        })?;
        let mut vm = Vm::<L>::with_compat(core)?;
        let opened = vm.open_libs();
        vm.host_result(opened)?;
        Ok(vm)
    }

    /// The limits this VM enforces.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Registers a global host function.
    pub fn register(
        &mut self,
        name: &str,
        f: impl Fn(&mut HostCtx<'_, L>) -> Result<usize, HostError> + 'static,
    ) -> Result<(), Error> {
        let host: Rc<HostFn<L>> = Rc::new(f);
        let result = (|| {
            let id = self.new_host_native(name, HostCallable::Closure(host), None)?;
            let globals = self.exec.globals;
            self.raw_set_str(globals, name, Value::Function(id))
        })();
        // After rendering any error (its value is not rooted): the new value
        // is rooted in the globals, whatever it replaced may be garbage, and
        // the host may call this in a loop.
        let result = self.host_result(result);
        self.host_safepoint();
        result
    }

    /// Sets a global to a plain value.
    pub fn set_global(&mut self, name: &str, value: HostValue) -> Result<(), Error> {
        let result = (|| {
            let v = self.value_from_host(&value)?;
            let globals = self.exec.globals;
            self.raw_set_str(globals, name, v)
        })();
        let result = self.host_result(result);
        self.host_safepoint();
        result
    }

    /// C++ `luaL_sandbox` then `luaL_sandboxthread`: library tables, the
    /// string metatable and the globals become read-only and safe; the
    /// thread then gets a fresh writable global table that reads through to
    /// them, and `_G` names it.
    #[inline]
    pub fn sandbox(&mut self) -> Result<(), Error> {
        vm_sandbox_core(&mut self.core, &mut self.host.state)
    }

    /// Loads a chunk into the global environment and runs it with no
    /// arguments; returns every result. Like C++ `lua_pcall` from the host,
    /// the chunk runs at C-call level 1 and cannot yield
    /// (`coroutine.isyieldable()` is false; `coroutine.yield` raises).
    #[inline]
    pub fn run(&mut self, chunk_name: &[u8], bytecode: &[u8]) -> Result<Vec<HostValue>, Error> {
        vm_run_dyn(&mut self.driver(None), chunk_name, bytecode)
    }

    /// Loads a chunk and runs it as C++ `lua_resume` runs the main thread:
    /// the chunk may yield to the host (`coroutine.yield` at any depth the
    /// thread can yield from), and [`Vm::resume`] continues it.
    #[inline]
    pub fn start(&mut self, chunk_name: &[u8], bytecode: &[u8]) -> Result<RunState, Error> {
        vm_start_dyn(&mut self.driver(None), chunk_name, bytecode)
    }

    /// Continues a chunk that yielded to the host, with `args` as the
    /// results of its `coroutine.yield`.
    #[inline]
    pub fn resume(&mut self, args: &[HostValue]) -> Result<RunState, Error> {
        vm_resume_dyn(&mut self.driver(None), args)
    }

    /// Loads `bytecode` without running it and returns the opcode of every
    /// instruction in every prototype, in code order (aux words skipped).
    /// For coverage tooling (the differential corpus checks it reaches every
    /// opcode the interpreter implements); not part of the embedding API.
    #[doc(hidden)]
    #[inline]
    pub fn opcodes(&mut self, bytecode: &[u8]) -> Result<Vec<u8>, Error> {
        vm_opcodes_core(&mut self.core, bytecode)
    }

    /// A full collection.
    pub fn collect(&mut self) -> CollectStats {
        self.drain_freed();
        let stats = self.full_gc();
        self.drain_freed();
        stats
    }

    /// Approximate heap bytes in use.
    pub fn memory_bytes(&self) -> usize {
        self.heap.total_bytes()
    }

    // ---- conversions ---------------------------------------------------

    #[inline]
    pub(crate) fn host_value(&self, v: Value) -> HostValue {
        host_value_core(&self.core, v)
    }

    #[inline]
    pub(crate) fn value_from_host(&mut self, v: &HostValue) -> crate::error::VmResult<Value> {
        value_from_host_core(&mut self.core, v)
    }

    /// The host-facing form of a Lua error: strings and numbers as text,
    /// anything else as C++ `lua_tostring` would fail on it.
    #[inline]
    pub(crate) fn render_error(&mut self, err: VmErr) -> Error {
        self.host.state.render_error(&mut self.core, err)
    }

    pub(crate) fn host_result<T>(&mut self, result: crate::error::VmResult<T>) -> Result<T, Error> {
        result.map_err(|t| self.render_error(t))
    }
}

#[inline(never)]
fn ctx_tostring_value_dyn(
    drv: &mut dyn VmDriver,
    args: Args,
    n: usize,
) -> Result<Vec<u8>, HostError> {
    let (v, depth, top, saved) = {
        let core = drv.core_mut();
        (
            core.arg_or_nil(args, n),
            core.frames_observed().len(),
            core.exec.top,
            core.saved_calls(),
        )
    };
    match tostring_value_dyn(drv, v) {
        Ok(id) => Ok(drv.core().heap.str_bytes(id).to_vec()),
        Err(t) => {
            let core = drv.core_mut();
            core.unwind(depth, top, saved);
            core.exec.top = top;
            Err(core.host_err(t))
        }
    }
}

#[inline(never)]
fn ctx_tostring_value_error_dyn(
    drv: &mut dyn VmDriver,
    args: Args,
    n: usize,
    prefix: &str,
    suffix: &str,
) -> HostError {
    let (v, depth, top, saved) = {
        let core = drv.core_mut();
        (
            core.arg_or_nil(args, n),
            core.frames_observed().len(),
            core.exec.top,
            core.saved_calls(),
        )
    };
    let id = match tostring_value_dyn(drv, v) {
        Ok(id) => id,
        Err(t) => {
            let core = drv.core_mut();
            core.unwind(depth, top, saved);
            core.exec.top = top;
            return core.host_err(t);
        }
    };
    let core = drv.core_mut();
    let where_prefix = core.where_prefix(1);
    let key_len = core.heap.str_bytes(id).len();
    let total = where_prefix
        .len()
        .saturating_add(prefix.len())
        .saturating_add(key_len)
        .saturating_add(suffix.len());
    if total > core.heap.string_limit || core.heap.check_alloc(total).is_err() {
        let memory = core.heap.memory_error();
        return core.host_err(memory);
    }
    let mut text = Vec::new();
    if text.try_reserve_exact(total).is_err() {
        let memory = core.heap.memory_error();
        return core.host_err(memory);
    }
    text.extend_from_slice(&where_prefix);
    text.extend_from_slice(prefix.as_bytes());
    text.extend_from_slice(core.heap.str_bytes(id));
    text.extend_from_slice(suffix.as_bytes());
    let throw = core.throw_string(&text, crate::error::ErrorKind::Runtime);
    core.host_err(throw)
}

#[inline(never)]
fn ctx_load_core(
    core: &mut Core,
    chunk_name: &[u8],
    bytecode: &[u8],
) -> Result<Result<(), LoadError>, HostError> {
    let env = core.exec.globals;
    match crate::bytecode::load::load(core, chunk_name, bytecode, env) {
        Ok(f) => {
            core.push(Value::Function(f))
                .map_err(|t| core.host_err(t))?;
            Ok(Ok(()))
        }
        Err(Error::Load(e)) => Ok(Err(e)),
        Err(_) => {
            let memory = core.heap.memory_error();
            Err(core.host_err(memory))
        }
    }
}

#[inline(never)]
fn vm_sandbox_core(core: &mut Core, compat: &mut CompatCore) -> Result<(), Error> {
    let result = (|| {
        core.sandbox_globals();
        let globals = core.exec.globals;
        let proxy = core.new_table(0, 0)?;
        let meta = core.new_table(0, 1)?;
        let index = core.tm(Tm::Index);
        core.raw_set(meta, Value::String(index), Value::Table(globals))?;
        core.heap.table_mut(meta).readonly = true;
        core.heap.table_mut(proxy).meta = Some(meta);
        core.exec.globals = proxy;
        core.heap.table_mut(proxy).safeenv = true;
        core.raw_set_str(proxy, "_G", Value::Table(proxy))
    })();
    result.map_err(|t| compat.render_error(core, t))
}

#[inline(never)]
fn host_value_core(core: &Core, v: Value) -> HostValue {
    match v {
        Value::Nil => HostValue::Nil,
        Value::Boolean(b) => HostValue::Boolean(b),
        Value::Number(n) => HostValue::Number(n),
        Value::Vector(v) => HostValue::Vector(v),
        Value::String(id) => HostValue::String(core.heap.str_bytes(id).to_vec()),
        other => HostValue::Object(other.type_name()),
    }
}

#[inline(never)]
fn value_from_host_core(core: &mut Core, v: &HostValue) -> crate::error::VmResult<Value> {
    Ok(match v {
        HostValue::Nil | HostValue::Object(_) => Value::Nil,
        HostValue::Boolean(b) => Value::Boolean(*b),
        HostValue::Number(n) => Value::Number(*n),
        HostValue::Vector(v) => Value::Vector(*v),
        HostValue::String(bytes) => Value::String(core.heap.intern(bytes)?),
    })
}

fn enter_resumed_core(core: &mut Core) {
    let main = core.main_thread;
    core.heap.thread_mut(main).status = ThreadStatus::Running;
    core.exec.c_calls = 1;
    core.exec.base_c_calls = 1;
    core.exec.resume_calls = 1;
    core.exec.epoch = core.exec.epoch.wrapping_add(1);
}

fn take_results_core(core: &mut Core, first: usize) -> Vec<HostValue> {
    let values = (first..core.exec.top)
        .map(|slot| host_value_core(core, core.get(slot)))
        .collect();
    core.exec.top = 0;
    values
}

fn reset_main_core(core: &mut Core) {
    let saved = Saved {
        c_calls: 0,
        base_c_calls: 0,
        epoch: core.exec.epoch,
    };
    core.unwind(0, 0, saved);
    core.exec.top = 0;
    core.reentry = 0;
    core.request.clear();
    let main = core.main_thread;
    core.heap.thread_mut(main).status = ThreadStatus::Running;
}

#[inline(never)]
fn load_main_dyn(
    drv: &mut dyn CompatDriver,
    chunk_name: &[u8],
    bytecode: &[u8],
) -> Result<crate::value::FnId, Error> {
    let core = drv.core_mut();
    if core.has_frames() || core.current != core.main_thread {
        return Err(Error::Host(
            "Vm::run called from inside a running call".to_owned(),
        ));
    }
    let env = core.exec.globals;
    match crate::bytecode::load::load(core, chunk_name, bytecode, env) {
        Ok(f) => {
            reset_main_core(core);
            Ok(f)
        }
        Err(error) => {
            compat_host_safepoint(drv);
            Err(error)
        }
    }
}

#[inline(never)]
fn finish_resume_dyn(
    drv: &mut dyn CompatDriver,
    result: crate::error::VmResult<Exit>,
) -> Result<RunState, Error> {
    let outcome = match result {
        Ok(Exit::Yielded { first, n }) => {
            let core = drv.core_mut();
            let values = (first..first.saturating_add(n))
                .map(|slot| host_value_core(core, core.get(slot)))
                .collect();
            core.exec.top = first;
            Ok(RunState::Yielded(values))
        }
        Ok(Exit::Finished) => {
            let core = drv.core_mut();
            let values = take_results_core(core, 0);
            reset_main_core(core);
            Ok(RunState::Finished(values))
        }
        Ok(Exit::Returned | Exit::Host(_)) => {
            reset_main_core(drv.core_mut());
            Err(Error::Host("the chunk left the main thread".to_owned()))
        }
        Err(throw) => {
            let (core, compat) = drv.split_core_compat();
            let error = compat.render_error(core, throw);
            reset_main_core(core);
            Err(error)
        }
    };
    compat_host_safepoint(drv);
    outcome
}

#[inline(never)]
fn vm_run_dyn(
    drv: &mut dyn CompatDriver,
    chunk_name: &[u8],
    bytecode: &[u8],
) -> Result<Vec<HostValue>, Error> {
    let f = load_main_dyn(drv, chunk_name, bytecode)?;
    let result = (|| {
        drv.core_mut().push(Value::Function(f))?;
        call_value_dyn(drv, 0, 0, MULTRET)
    })();
    let outcome = match result {
        Ok(()) => Ok(take_results_core(drv.core_mut(), 0)),
        Err(throw) => {
            let (core, compat) = drv.split_core_compat();
            let error = compat.render_error(core, throw);
            reset_main_core(core);
            Err(error)
        }
    };
    compat_host_safepoint(drv);
    outcome
}

#[inline(never)]
fn vm_start_dyn(
    drv: &mut dyn CompatDriver,
    chunk_name: &[u8],
    bytecode: &[u8],
) -> Result<RunState, Error> {
    let f = load_main_dyn(drv, chunk_name, bytecode)?;
    let result = (|| {
        let core = drv.core_mut();
        core.push(Value::Function(f))?;
        enter_resumed_core(core);
        core.push_call(0, 0, MULTRET, CallMode::Plain)?;
        core.mark_thread_base();
        execute_from_dyn(drv, 0)
    })();
    finish_resume_dyn(drv, result)
}

#[inline(never)]
fn vm_resume_dyn(drv: &mut dyn CompatDriver, args: &[HostValue]) -> Result<RunState, Error> {
    {
        let core = drv.core();
        let main = core.main_thread;
        if core.current != main || core.heap.thread(main).status != ThreadStatus::Suspended {
            return Err(Error::Host("Vm::resume without a yielded chunk".to_owned()));
        }
    }
    let result = (|| {
        let core = drv.core_mut();
        for arg in args {
            let v = value_from_host_core(core, arg)?;
            core.push(v)?;
        }
        enter_resumed_core(core);
        match core.complete_yield_from_host(args.len())? {
            Some(exit) => Ok(exit),
            None => execute_from_dyn(drv, 0),
        }
    })();
    finish_resume_dyn(drv, result)
}

#[inline(never)]
fn vm_opcodes_core(core: &mut Core, bytecode: &[u8]) -> Result<Vec<u8>, Error> {
    use crate::bytecode::{insn_op, op};
    let env = core.exec.globals;
    let f = crate::bytecode::load::load(core, b"=opcodes", bytecode, env)?;
    let mut pending = match core.heap.function(f) {
        Function::Lua(closure) => vec![closure.proto_id],
        Function::Native(_) => Vec::new(),
    };
    let mut ops = Vec::new();
    while let Some(id) = pending.pop() {
        let proto = core.heap.proto(id);
        let mut skip = false;
        for &insn in proto.code.iter() {
            if skip {
                skip = false;
                continue;
            }
            let code = insn_op(insn);
            skip = op::has_aux(code);
            ops.push(code);
        }
        pending.extend(proto.children().iter().copied());
    }
    Ok(ops)
}
