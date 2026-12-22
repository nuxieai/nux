//! A VM with its host (docs/luau-safe-vm-embedding-core.md, section 2.2).
//!
//! [`HostedVm`] is the [`Core`] (plain data), the host's state `H`, and
//! the host's function table. The core cannot run a host function: it
//! does not know `H`. Its frame loop leaves with [`Exit::Host`] when the
//! native on top is one, and the driver here runs the entry and hands the
//! result back with [`Core::finish_native`]. The driver also makes every
//! call that runs to completion from Rust ([`HostedVm::call_value`] and
//! what is built on it), since such a call may reach a host function.
//!
//! A host function is a plain `fn` pointer in the table, named in the core
//! by its [`HostFnId`] and a `u32` of host data (`NativeFn::HostPlain` or
//! `NativeFn::HostFull`). A plain one runs in the frame loop through
//! [`Dispatch`]; a full one at the driver. A host
//! that keeps state per native (the lane-6 API's closures, `compat.rs`)
//! marks its entries as owning their data: when the collector frees such a
//! native, the core lists `(id, data)` ([`Heap::take_freed_natives`](crate::heap::Heap::take_freed_natives)) for
//! the host to release.

use crate::call::{CallMode, Exit, Flow, HostCall};
use crate::error::{Error, ErrorKind, Throw, VmResult};
use crate::heap::{Function, NativeClosure};
use crate::host::{CallStatus, HostError, HostedCtx};
use crate::limits::Limits;
use crate::meta::Meta;
use crate::native::{Args, HostFnId, NativeFn};
use crate::roots::Root;
use crate::stack::Stack;
use crate::thread::ThreadId;
use crate::value::{FnId, StrId, Value};
use crate::vm::{Core, MIN_STACK};

/// What a host lends to the Lua calls it makes: borrowed host data that
/// lives only as long as one call from Rust (a renderer for a draw call).
/// The driver carries the loan down that call, through every Lua and
/// host frame it runs, to each host function it reaches
/// ([`HostedCtx::loan`], [`PlainCtx::loan`]); nothing stores it. The VM
/// never looks inside it.
pub trait LoanFamily: 'static {
    /// The loan, borrowed for `'l` (typically `dyn Trait + 'l`).
    type Loan<'l>: ?Sized + 'l;

    /// The loan with its lifetime shortened to the borrow. For
    /// `dyn Trait + 'l` the body is `loan`: the compiler does the
    /// coercion for a trait object, but not for a generic associated type.
    fn shorten<'a, 'l: 'a>(loan: &'a mut Self::Loan<'l>) -> &'a mut Self::Loan<'a>;
}

/// The loan family of a host that lends nothing.
#[derive(Debug)]
pub enum NoLoan {}

impl LoanFamily for NoLoan {
    type Loan<'l> = NoLoan;

    fn shorten<'a, 'l: 'a>(loan: &'a mut NoLoan) -> &'a mut NoLoan {
        loan
    }
}

/// The loan a call carries, if it carries one.
pub type Lent<'a, H> = Option<&'a mut <<H as Host>::Loans as LoanFamily>::Loan<'a>>;

/// `loan`, reborrowed for a nested call.
#[inline]
pub(crate) fn reborrow<'b, H: Host>(loan: &'b mut Lent<'_, H>) -> Lent<'b, H> {
    loan.as_deref_mut().map(<H::Loans as LoanFamily>::shorten)
}

/// The host side of a [`HostedVm`]: what the frame loop asks the host
/// while it runs (through [`Dispatch`]).
pub trait Host: 'static {
    /// What the host lends to a call ([`NoLoan`] for none).
    type Loans: LoanFamily;

    /// C++ `lua_callbacks()->interrupt` (GC steps excluded): asked at
    /// `CALL`, `CALLFB`, `RETURN`, `JUMPBACK`, `JUMPX`, `FORNLOOP`,
    /// `FORGLOOP` and every string pattern step while the core's
    /// `interrupt_on` is set; an error stops the script with that error.
    fn interrupt(&mut self) -> Result<(), HostError> {
        Ok(())
    }

    /// C++ `lua_registeruserdatadirectfieldget`: the value of field
    /// `field` of the userdata whose payload key is `key`, read by
    /// `GETTABLEKS` before `__index`; `None` falls back to `__index`. Asked
    /// only for tags the host marked (`Core::mark_direct_field_tag`).
    fn direct_field(&mut self, tag: u8, key: u64, field: &[u8]) -> Option<f64> {
        let _ = (tag, key, field);
        None
    }
}

/// Object-safe driver bridging a [`HostedVm<H>`] and its active call loan into
/// the non-generic execution/call/metamethod engine so all driver logic compiles
/// once across every `Host` and `LoanFamily`.
pub(crate) trait VmDriver {
    fn core(&self) -> &Core;
    fn core_mut(&mut self) -> &mut Core;
    fn run_frames(&mut self) -> VmResult<Exit>;
    fn invoke_host(&mut self, call: HostCall) -> Result<usize, HostError>;
}

struct HostedDriver<'v, 'l, H: Host> {
    vm: &'v mut HostedVm<H>,
    loan: Lent<'l, H>,
}

impl<H: Host> VmDriver for HostedDriver<'_, '_, H> {
    #[inline]
    fn core(&self) -> &Core {
        &self.vm.core
    }

    #[inline]
    fn core_mut(&mut self) -> &mut Core {
        &mut self.vm.core
    }

    fn run_frames(&mut self) -> VmResult<Exit> {
        self.vm.core.run_frames(&mut Hosted {
            host: &mut *self.vm.host,
            fns: &self.vm.fns,
            loan: reborrow::<H>(&mut self.loan),
        })
    }

    fn invoke_host(&mut self, call: HostCall) -> Result<usize, HostError> {
        self.vm.invoke_host(call, reborrow::<H>(&mut self.loan))
    }
}

#[inline(never)]
pub(crate) fn execute_from_dyn(drv: &mut dyn VmDriver, floor: usize) -> VmResult<Exit> {
    let entry = drv.core().current;
    let mut host_call = None;
    loop {
        let next = match host_call.take() {
            Some(call) => Ok(Exit::Host(call)),
            None => drv.run_frames(),
        };
        let err = match next {
            Ok(Exit::Host(call)) => match run_host_call_dyn(drv, call) {
                Ok(Flow::Exit(Exit::Host(call))) => {
                    host_call = Some(call);
                    continue;
                }
                Ok(Flow::Exit(exit)) => return Ok(exit),
                Ok(Flow::Inline | Flow::Continue) => continue,
                Err(err) => err,
            },
            Ok(exit) => return Ok(exit),
            Err(err) => err,
        };
        let throw = drv.core_mut().take_throw(err);
        catch_dyn(drv, throw, entry, floor)?;
    }
}

#[inline(never)]
fn run_host_call_dyn(drv: &mut dyn VmDriver, call: HostCall) -> VmResult<Flow> {
    let args = match call {
        HostCall::Call { args, .. } | HostCall::Cont { args, .. } => args,
    };
    let pending = {
        let core = drv.core_mut();
        let pending = core.host_errors.len();
        core.host_depth = core.host_depth.saturating_add(1);
        pending
    };
    let result = drv.invoke_host(call);
    let core = drv.core_mut();
    core.host_depth = core.host_depth.saturating_sub(1);
    let result = result.map_err(|e| core.raise_host_error(e));
    core.host_errors.truncate(pending);
    core.finish_native(args, result)
}

#[inline(never)]
fn catch_dyn(
    drv: &mut dyn VmDriver,
    throw: Throw,
    entry: ThreadId,
    floor: usize,
) -> VmResult<()> {
    let Some(mut catcher) = drv.core_mut().find_catcher(throw, entry, floor)? else {
        return Ok(());
    };
    if let Some(slot) = catcher.catch.handler {
        catcher.throw = run_error_handler_dyn(drv, slot as usize, catcher.throw);
    }
    drv.core_mut().finish_catch(catcher);
    Ok(())
}

#[inline(never)]
fn run_error_handler_dyn(drv: &mut dyn VmDriver, slot: usize, throw: Throw) -> Throw {
    let at = drv.core().scratch();
    let result = (|| {
        let core = drv.core_mut();
        core.ensure_stack(at.saturating_add(2).saturating_add(MIN_STACK))?;
        let handler = core.get(slot);
        core.set(at, handler);
        core.set(at.saturating_add(1), throw.value);
        core.exec.top = at.saturating_add(2);
        call_value_dyn(drv, at, 1, 1)
    })();
    match result {
        Ok(()) => Throw {
            value: drv.core().get(at),
            kind: ErrorKind::Runtime,
        },
        Err(second) => {
            let core = drv.core_mut();
            let second = core.take_throw(second);
            core.handler_failed(throw, second)
        }
    }
}

#[inline(never)]
pub(crate) fn call_value_dyn(
    drv: &mut dyn VmDriver,
    func: usize,
    nargs: usize,
    nresults: i32,
) -> VmResult<()> {
    let saved_pc = {
        let core = drv.core_mut();
        if core.reentry >= core.limits.max_reentry {
            return Err(core.runtime_error("C stack overflow"));
        }
        core.reentry = core.reentry.saturating_add(1);
        core.exec.pc
    };
    let result = call_value_inner_dyn(drv, func, nargs, nresults);
    let core = drv.core_mut();
    core.reentry = core.reentry.saturating_sub(1);
    core.exec.pc = saved_pc;
    result
}

fn call_value_inner_dyn(
    drv: &mut dyn VmDriver,
    func: usize,
    nargs: usize,
    nresults: i32,
) -> VmResult<()> {
    let floor = {
        let core = drv.core_mut();
        core.push_call(func, nargs, nresults, CallMode::Counted)?;
        core.mark_boundary();
        core.frames_observed().len().saturating_sub(1)
    };
    match execute_from_dyn(drv, floor)? {
        Exit::Returned => Ok(()),
        _ => Err(drv
            .core_mut()
            .runtime_error("internal error: a thread left a host call")),
    }
}

#[inline(never)]
pub(crate) fn call_function_dyn(
    drv: &mut dyn VmDriver,
    f: Value,
    args: &[Value],
    nresults: i32,
) -> VmResult<Value> {
    let (saved_top, at) = {
        let core = drv.core_mut();
        let saved_top = core.exec.top;
        let at = core.scratch();
        core.ensure_stack(
            at.saturating_add(1)
                .saturating_add(args.len())
                .saturating_add(MIN_STACK),
        )?;
        core.set(at, f);
        for (i, &v) in args.iter().enumerate() {
            core.set(at.saturating_add(1).saturating_add(i), v);
        }
        core.exec.top = at.saturating_add(1).saturating_add(args.len());
        (saved_top, at)
    };
    call_value_dyn(drv, at, args.len(), nresults)?;
    let core = drv.core_mut();
    let result = if nresults > 0 {
        core.get(at)
    } else {
        Value::Nil
    };
    core.exec.top = saved_top;
    Ok(result)
}

#[inline(never)]
pub(crate) fn meta_now_dyn(drv: &mut dyn VmDriver, meta: Meta) -> VmResult<Value> {
    match meta {
        Meta::Done(v) => Ok(v),
        Meta::Call(call) => {
            let args = call.args.get(..call.nargs).unwrap_or_default();
            let v = call_function_dyn(drv, call.f, args, call.nresults)?;
            drv.core_mut().apply_post(call.post, v)
        }
    }
}

#[inline(never)]
pub(crate) fn tostring_value_dyn(drv: &mut dyn VmDriver, value: Value) -> VmResult<StrId> {
    let step = drv.core_mut().tostring_step(value)?;
    match meta_now_dyn(drv, step)? {
        Value::String(id) => Ok(id),
        _ => Err(drv
            .core_mut()
            .lib_error("'__tostring' must return a string")),
    }
}

/// The host as the frame loop sees it: object-safe, so the interpreter is
/// compiled once, on `Core`, for every host.
pub(crate) trait Dispatch {
    fn interrupt(&mut self) -> Result<(), HostError>;
    fn direct_field(&mut self, tag: u8, key: u64, field: &[u8]) -> Option<f64>;
    /// Runs plain host function `id` with `data` on the core's frameless
    /// native (or its frame), its arguments at `args`.
    fn call_plain(
        &mut self,
        core: &mut Core,
        id: HostFnId,
        data: u32,
        args: Args,
    ) -> Result<usize, HostError>;
}

/// The driver's [`Dispatch`]: the host and its function table, split from
/// the core by field.
struct Hosted<'a, 'l, H: Host> {
    host: &'a mut H,
    fns: &'a [HostEntry<H>],
    loan: Lent<'l, H>,
}

impl<H: Host> Dispatch for Hosted<'_, '_, H> {
    #[inline]
    fn interrupt(&mut self) -> Result<(), HostError> {
        self.host.interrupt()
    }

    #[inline]
    fn call_plain(
        &mut self,
        core: &mut Core,
        id: HostFnId,
        data: u32,
        args: Args,
    ) -> Result<usize, HostError> {
        let Some(&HostEntry::Plain(f)) = self.fns.get(id.index()) else {
            return Err(HostError::raw(
                "internal error: not a plain host function entry",
            ));
        };
        let pending = core.host_errors.len();
        let result = f(&mut PlainCtx {
            core,
            host: self.host,
            fns: self.fns,
            loan: reborrow::<H>(&mut self.loan),
            args,
            data,
        });
        // The caller raises the error at once: nothing collects before it
        // is on the stack.
        core.host_errors.truncate(pending);
        result
    }

    #[inline]
    fn direct_field(&mut self, tag: u8, key: u64, field: &[u8]) -> Option<f64> {
        self.host.direct_field(tag, key, field)
    }
}

/// A full host function: its arguments are in `ctx`; it returns how many
/// of its top values are its results (C++ `lua_CFunction`). It may call
/// back into Lua and yield; it runs at the driver.
pub type HostFnPtr<H> = fn(&mut HostedCtx<'_, H>) -> Result<usize, HostError>;

/// A plain host function: it cannot call Lua or yield (its context has no
/// way to), so `CALL` runs it frameless, in the frame loop.
pub type HostPlainPtr<H> = fn(&mut PlainCtx<'_, H>) -> Result<usize, HostError>;

/// A plain host function's view of its call: the core (it derefs to
/// [`Core`]), the host's state, its arguments and its data.
pub struct PlainCtx<'a, H: Host> {
    core: &'a mut Core,
    host: &'a mut H,
    fns: &'a [HostEntry<H>],
    loan: Lent<'a, H>,
    args: Args,
    data: u32,
}

impl<H: Host> PlainCtx<'_, H> {
    /// The host's state.
    #[inline]
    pub fn host(&mut self) -> &mut H {
        self.host
    }

    /// The loan the call that reached this function carries.
    #[inline]
    pub fn loan(&mut self) -> Option<&mut <H::Loans as LoanFamily>::Loan<'_>> {
        reborrow::<H>(&mut self.loan)
    }

    /// The function's frame: its arguments, then what it pushes.
    #[inline]
    pub fn stack(&mut self) -> Stack<'_> {
        Stack {
            core: self.core,
            base: self.args.base,
        }
    }

    /// The frame and the host's state at once.
    #[inline]
    pub fn split(&mut self) -> (Stack<'_>, &mut H) {
        (
            Stack {
                core: self.core,
                base: self.args.base,
            },
            self.host,
        )
    }

    /// Pushes a function value for host entry `id` with `data`
    /// ([`HostedVm::host_function`]).
    pub fn push_host_function(
        &mut self,
        name: &str,
        id: HostFnId,
        data: u32,
    ) -> Result<(), HostError> {
        let func = native_for(self.fns, self.core.roots.vm_id(), id, data)?;
        let f = self.core.new_host_closure(name, func);
        let f = f.map_err(|e| self.core.host_err(e))?;
        self.stack().push(Value::Function(f))
    }

    /// The function's host data (`HostedVm::new_host_function`).
    #[inline]
    pub fn data(&self) -> u32 {
        self.data
    }

    /// The number of arguments.
    #[inline]
    pub fn arg_count(&self) -> usize {
        self.args.nargs
    }
}

impl<H: Host> std::ops::Deref for PlainCtx<'_, H> {
    type Target = Core;
    #[inline]
    fn deref(&self) -> &Core {
        self.core
    }
}

impl<H: Host> std::ops::DerefMut for PlainCtx<'_, H> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Core {
        self.core
    }
}

/// A host function's continuation (C++ `lua_Continuation`): runs when a
/// call the function requested returns (or, protected, fails), or when a
/// yield it made is resumed.
pub type HostContPtr<H> = fn(&mut HostedCtx<'_, H>, CallStatus) -> Result<usize, HostError>;

/// One entry of a host function table.
pub enum HostEntry<H: Host> {
    /// A full function. `k` is the continuation entry its requested calls
    /// and yields resume in, if it has one.
    Full {
        f: HostFnPtr<H>,
        k: Option<HostFnId>,
    },
    /// A plain function.
    Plain(HostPlainPtr<H>),
    /// A continuation.
    Cont(HostContPtr<H>),
}

/// The VM core with a host.
///
/// `core` and `host` are boxed so moving or swapping a `HostedVm` (for
/// example across facade lending boundaries) moves only pointers rather than
/// copying the multi-kilobyte `Core` and `Compat` state by value.
pub struct HostedVm<H: Host> {
    pub(crate) core: Box<Core>,
    pub(crate) host: Box<H>,
    fns: Vec<HostEntry<H>>,
}

impl<H: Host> std::ops::Deref for HostedVm<H> {
    type Target = Core;
    #[inline]
    fn deref(&self) -> &Core {
        &self.core
    }
}

impl<H: Host> std::ops::DerefMut for HostedVm<H> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

impl Core {
    /// C++ `luaL_openlibs`, compiled once across every host.
    #[inline(never)]
    pub(crate) fn open_libs(&mut self) -> VmResult<()> {
        crate::libs::base::open(self)?;
        crate::libs::coroutine::open(self)?;
        crate::libs::string::open(self)?;
        crate::libs::table::open(self)?;
        crate::libs::math::open(self)?;
        crate::libs::bit32::open(self)?;
        crate::libs::buffer::open(self)?;
        crate::libs::vector::open(self)?;
        crate::libs::utf8::open(self)?;
        crate::libs::os::open(self)?;
        crate::libs::debug::open(self)?;
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn check_entry(&self) -> Result<(), Error> {
        if self.host_depth == 0 && (self.has_frames() || self.current != self.main_thread) {
            return Err(Error::Host(
                "the main thread is suspended in a yield; resume it before calling into the VM"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn callee_slot(&self, base: usize, nargs: usize) -> Result<usize, HostError> {
        self.exec
            .top
            .checked_sub(nargs)
            .and_then(|s| s.checked_sub(1))
            .filter(|&s| s >= base)
            .ok_or_else(|| HostError::raw("not enough values on the frame for the call"))
    }
}

impl<H: Host> HostedVm<H> {
    pub(crate) fn from_core(core: Core, host: H) -> HostedVm<H> {
        HostedVm {
            core: Box::new(core),
            host: Box::new(host),
            fns: Vec::new(),
        }
    }

    /// The host's state.
    #[inline]
    pub fn host(&self) -> &H {
        &self.host
    }

    /// The host's state, writable.
    #[inline]
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// A VM with the given limits, the libraries opened, and `host`.
    pub fn with_host(limits: Limits, host: H) -> Result<HostedVm<H>, Error> {
        let core = Core::with_limits_bare(limits).map_err(|_| Error::Lua {
            kind: ErrorKind::Memory,
            message: b"not enough memory".to_vec(),
        })?;
        let mut vm = HostedVm::from_core(core, host);
        vm.open_libs().map_err(|e| vm.core.error_of_err(e))?;
        Ok(vm)
    }

    /// C++ `luaL_openlibs`.
    pub(crate) fn open_libs(&mut self) -> VmResult<()> {
        self.core.open_libs()
    }

    /// Refuses the API on top of a main thread parked in a yield.
    #[inline]
    pub(crate) fn check_entry(&self) -> Result<(), Error> {
        self.core.check_entry()
    }

    /// Runs `op` on a frame of its own above the stack in use: the host's
    /// way to push values and make calls from outside a host function (a
    /// host function's context is the same type). The frame is dropped
    /// when `op` returns. An error, from `op` or from a call it made,
    /// unwinds what the frame started and comes back as an [`Error`].
    pub fn enter<R>(
        &mut self,
        op: impl FnOnce(&mut HostedCtx<'_, H>) -> Result<R, HostError>,
    ) -> Result<R, Error> {
        self.enter_with(None, op)
    }

    /// [`HostedVm::enter`] with `loan` lent to every call `op` makes: host
    /// functions those calls reach see it ([`HostedCtx::loan`]).
    pub fn enter_lent<R>(
        &mut self,
        loan: &mut <H::Loans as LoanFamily>::Loan<'_>,
        op: impl FnOnce(&mut HostedCtx<'_, H>) -> Result<R, HostError>,
    ) -> Result<R, Error> {
        self.enter_with(Some(<H::Loans as LoanFamily>::shorten(loan)), op)
    }

    pub(crate) fn enter_with<R>(
        &mut self,
        loan: Lent<'_, H>,
        op: impl FnOnce(&mut HostedCtx<'_, H>) -> Result<R, HostError>,
    ) -> Result<R, Error> {
        let mut loan = loan;
        self.check_entry()?;
        let top = self.core.exec.top;
        let base = self.core.scratch();
        self.core
            .ensure_stack(base.saturating_add(MIN_STACK))
            .map_err(|e| self.core.error_of_err(e))?;
        self.core.exec.top = base;
        let (depth, saved) = (self.core.frames_observed().len(), self.core.saved_calls());
        let pending = self.core.host_errors.len();
        let result = op(&mut HostedCtx {
            vm: self,
            loan: reborrow::<H>(&mut loan),
            args: Args { base, nargs: 0 },
            cont: None,
            data: 0,
        });
        let result = result.map_err(|e| {
            let err = self.core.raise_host_error(e);
            let throw = self.core.take_throw(err);
            self.core.unwind(depth, base, saved);
            if depth == 0 {
                self.core.request.clear();
            }
            self.core.error_of(throw)
        });
        self.core.host_errors.truncate(pending);
        self.core.exec.top = top;
        // The interpreter's safepoints run only in calls: an `enter` that
        // only pushes (tables, strings, buffers) would leave its garbage
        // uncollected however often it runs. What it pushed is above the
        // caller's top now, so nothing it made is live unless rooted.
        self.core.safepoint();
        result
    }

    /// Adds an entry to the host function table. With `owns_data`, a
    /// native of this entry names host state by its data, which the host
    /// releases when the collector frees the native: the sweep lists it,
    /// and [`HostedVm::drain_freed_natives`] hands it to the host.
    pub fn add_host_fn(&mut self, entry: HostEntry<H>, owns_data: bool) -> Result<HostFnId, Error> {
        let vm = self.core.roots.vm_id();
        if let HostEntry::Full { k: Some(k), .. } = &entry
            && k.vm() != vm
        {
            return Err(Error::Host("a continuation entry of another VM".to_owned()));
        }
        let id = u32::try_from(self.fns.len())
            .map(|index| HostFnId::new(vm, index))
            .map_err(|_| Error::Host("too many host function entries".to_owned()))?;
        self.fns.push(entry);
        self.core.heap.set_host_owned(id, owns_data);
        Ok(id)
    }

    /// Hands each native of an `owns_data` entry that the collector freed
    /// since the last drain to `f`, with the host's state, exactly once.
    /// The list keeps its storage, so a drain allocates nothing.
    pub fn drain_freed_natives(&mut self, mut f: impl FnMut(&mut H, HostFnId, u32)) {
        let host = &mut self.host;
        for (id, data) in self.core.heap.drain_freed_natives() {
            f(host, id, data);
        }
    }

    /// A function value for host entry `id` with `data` (C++
    /// `lua_pushcclosurek` with the data in place of upvalues), kept alive
    /// by the returned root until the host releases it. Calls from Lua run
    /// it frameless when the entry is plain. An id this host did not add,
    /// or a continuation entry, is an error.
    pub fn host_function(&mut self, name: &str, id: HostFnId, data: u32) -> Result<Root, Error> {
        let f = self.new_host_function(name, id, data)?;
        let root = self.core.roots.insert(Value::Function(f))?;
        // A host-level allocation ends at a safepoint, as `enter` does (the
        // new function is rooted by now): a host making and releasing
        // functions in a loop would otherwise never collect.
        self.core.safepoint();
        Ok(root)
    }

    pub(crate) fn new_host_function(
        &mut self,
        name: &str,
        id: HostFnId,
        data: u32,
    ) -> Result<FnId, Error> {
        let func = native_for(&self.fns, self.core.roots.vm_id(), id, data)?;
        self.core
            .new_host_closure(name, func)
            .map_err(|e| self.core.error_of_err(e))
    }

    // ---- the driver --------------------------------------------------------

    /// Runs frames until the frame on top at entry returns (or, for the
    /// main thread's base frame, until it finishes or yields to the host).
    /// Errors are caught by `pcall`/`xpcall` frames at or above that frame;
    /// an error no frame catches is returned with the frames left in place
    /// for the caller to unwind.
    #[inline]
    pub(crate) fn run_frames_with(&mut self, loan: Lent<'_, H>) -> VmResult<Exit> {
        self.core.run_frames(&mut Hosted {
            host: &mut *self.host,
            fns: &self.fns,
            loan,
        })
    }

    pub(crate) fn invoke_host(&mut self, call: HostCall, loan: Lent<'_, H>) -> Result<usize, HostError> {
        let mut loan = loan;
        match call {
            HostCall::Call { id, data, args } => {
                let Some(&HostEntry::Full { f, k }) = self.fns.get(id.index()) else {
                    return Err(HostError::raw("internal error: not a host function entry"));
                };
                let mut ctx = HostedCtx {
                    vm: self,
                    loan: reborrow::<H>(&mut loan),
                    args,
                    cont: k,
                    data,
                };
                f(&mut ctx)
            }
            HostCall::Cont {
                k,
                data,
                args,
                status,
            } => {
                let Some(&HostEntry::Cont(f)) = self.fns.get(k.index()) else {
                    return Err(HostError::raw(
                        "internal error: not a host continuation entry",
                    ));
                };
                let mut ctx = HostedCtx {
                    vm: self,
                    loan: reborrow::<H>(&mut loan),
                    args,
                    cont: Some(k),
                    data,
                };
                f(&mut ctx, status)
            }
        }
    }

    /// Calls `f(args..)` from Rust with `nresults` results (0 or 1) and
    /// returns the first, restoring `top`.
    #[cfg(test)]
    #[inline]
    pub(crate) fn call_function(
        &mut self,
        f: Value,
        args: &[Value],
        nresults: i32,
        loan: Lent<'_, H>,
    ) -> VmResult<Value> {
        let mut drv = HostedDriver { vm: self, loan };
        call_function_dyn(&mut drv, f, args, nresults)
    }
}

/// The native for host entry `id` with `data`: frameless when the entry is
/// plain. A continuation entry, one the host did not add, or one of
/// another VM (`vm` is this VM's id) is refused.
fn native_for<H: Host>(
    fns: &[HostEntry<H>],
    vm: u32,
    id: HostFnId,
    data: u32,
) -> Result<NativeFn, Error> {
    if id.vm() != vm {
        return Err(Error::Host(
            "a host function entry of another VM".to_owned(),
        ));
    }
    match fns.get(id.index()) {
        Some(HostEntry::Plain(_)) => Ok(NativeFn::HostPlain(id, data)),
        Some(HostEntry::Full { .. }) => Ok(NativeFn::HostFull(id, data)),
        Some(HostEntry::Cont(_)) | None => {
            Err(Error::Host("not a function entry of this host".to_owned()))
        }
    }
}

impl Core {
    /// A native closure for a host function.
    pub(crate) fn new_host_closure(&mut self, name: &str, func: NativeFn) -> VmResult<FnId> {
        self.heap.new_function(Function::Native(NativeClosure {
            func,
            name: Box::from(name),
            upvals: Box::default(),
        }))
    }
}

// ---- a full host function's context ---------------------------------------
//
// The lane-6 API's `HostCtx` is this type with its own host and its own
// methods (`embed/`), so the names here are ones it does not use.

impl<H: Host> HostedCtx<'_, H> {
    /// The host's state.
    #[inline]
    pub fn host(&mut self) -> &mut H {
        &mut self.vm.host
    }

    /// The loan the call that reached this function carries
    /// ([`HostedVm::enter_lent`]), if any.
    #[inline]
    pub fn loan(&mut self) -> Option<&mut <H::Loans as LoanFamily>::Loan<'_>> {
        reborrow::<H>(&mut self.loan)
    }

    /// The VM and the loan at once: a host function that lends the VM
    /// elsewhere while it runs keeps the loan for what it calls.
    #[inline]
    pub fn vm_and_loan(&mut self) -> (&mut HostedVm<H>, Lent<'_, H>) {
        (&mut *self.vm, reborrow::<H>(&mut self.loan))
    }

    /// The function's host data.
    #[inline]
    pub fn data(&self) -> u32 {
        self.data
    }

    /// The function's frame: its arguments, then what it pushes.
    #[inline]
    pub fn stack(&mut self) -> Stack<'_> {
        Stack {
            core: &mut self.vm.core,
            base: self.args.base,
        }
    }

    /// The frame and the host's state at once.
    #[inline]
    pub fn split(&mut self) -> (Stack<'_>, &mut H) {
        let vm = &mut *self.vm;
        (
            Stack {
                core: &mut vm.core,
                base: self.args.base,
            },
            &mut vm.host,
        )
    }

    /// C++ `lua_call`: calls the function under the top `nargs` values and
    /// leaves `nresults` results in their place (all of them with
    /// `nresults < 0`). An error propagates as the host function's.
    #[inline]
    pub fn call_top(&mut self, nargs: usize, nresults: i32) -> Result<(), HostError> {
        let base = self.args.base;
        let loan = reborrow::<H>(&mut self.loan);
        let mut drv = HostedDriver { vm: self.vm, loan };
        ctx_call_top_dyn(&mut drv, base, nargs, nresults)
    }

    /// C++ `lua_pcall` without a handler: `call_top`, but an error is
    /// caught. The error's value is then on top, in place of the function
    /// and its arguments, and its status is returned.
    #[inline]
    pub fn pcall_top(&mut self, nargs: usize, nresults: i32) -> Result<CallStatus, HostError> {
        let base = self.args.base;
        let loan = reborrow::<H>(&mut self.loan);
        let mut drv = HostedDriver { vm: self.vm, loan };
        ctx_pcall_top_dyn(&mut drv, base, nargs, nresults)
    }

    /// C++ `luaL_tolstring`: pushes the value at `i` rendered as `tostring`
    /// does (`__tostring` honored).
    #[inline]
    pub fn push_tostring(&mut self, i: isize) -> Result<(), HostError> {
        let base = self.args.base;
        let loan = reborrow::<H>(&mut self.loan);
        let mut drv = HostedDriver { vm: self.vm, loan };
        ctx_push_tostring_dyn(&mut drv, base, i)
    }

    /// C++ `lua_getfield`: pushes field `name` of the value at `i`,
    /// `__index` honored.
    #[inline]
    pub fn push_field(&mut self, i: isize, name: &[u8]) -> Result<(), HostError> {
        let base = self.args.base;
        let loan = reborrow::<H>(&mut self.loan);
        let mut drv = HostedDriver { vm: self.vm, loan };
        ctx_push_field_dyn(&mut drv, base, i, name)
    }

    /// C++ `luau_load` with the running thread's globals: pushes the
    /// chunk's main function. Nothing runs.
    #[inline]
    pub fn push_loaded(&mut self, chunk_name: &[u8], bytecode: &[u8]) -> Result<(), Error> {
        ctx_push_loaded_core(&mut self.vm.core, chunk_name, bytecode)
    }

    /// Pushes a function value for host entry `id` with `data`
    /// ([`HostedVm::host_function`]).
    pub fn push_host_function(
        &mut self,
        name: &str,
        id: HostFnId,
        data: u32,
    ) -> Result<(), HostError> {
        let f = self.vm.new_host_function(name, id, data)?;
        self.stack().push(Value::Function(f))
    }
}

#[inline(never)]
fn ctx_call_top_dyn(
    drv: &mut dyn VmDriver,
    base: usize,
    nargs: usize,
    nresults: i32,
) -> Result<(), HostError> {
    let func = drv.core().callee_slot(base, nargs)?;
    call_value_dyn(drv, func, nargs, nresults).map_err(|e| drv.core_mut().host_err(e))
}

#[inline(never)]
fn ctx_pcall_top_dyn(
    drv: &mut dyn VmDriver,
    base: usize,
    nargs: usize,
    nresults: i32,
) -> Result<CallStatus, HostError> {
    let func = drv.core().callee_slot(base, nargs)?;
    let (depth, saved) = {
        let core = drv.core_mut();
        (core.frames_observed().len(), core.saved_calls())
    };
    match call_value_dyn(drv, func, nargs, nresults) {
        Ok(()) => Ok(CallStatus::Ok),
        Err(err) => {
            let core = drv.core_mut();
            let throw = core.take_throw(err);
            core.unwind(depth, func, saved);
            if depth == 0 {
                core.request.clear();
            }
            core.set(func, throw.value);
            core.exec.top = func.saturating_add(1);
            Ok(CallStatus::Error(throw.kind))
        }
    }
}

#[inline(never)]
fn ctx_push_tostring_dyn(
    drv: &mut dyn VmDriver,
    base: usize,
    i: isize,
) -> Result<(), HostError> {
    let v = {
        let core = drv.core_mut();
        Stack { core, base }
            .slot(i)
            .map_or(Value::Nil, |s| core.get(s))
    };
    let s = tostring_value_dyn(drv, v).map_err(|e| drv.core_mut().host_err(e))?;
    let core = drv.core_mut();
    Stack { core, base }.push(Value::String(s))
}

#[inline(never)]
fn ctx_push_field_dyn(
    drv: &mut dyn VmDriver,
    base: usize,
    i: isize,
    name: &[u8],
) -> Result<(), HostError> {
    let object = {
        let core = drv.core_mut();
        Stack { core, base }
            .slot(i)
            .map_or(Value::Nil, |s| core.get(s))
    };
    let got = (|| {
        let step = {
            let core = drv.core_mut();
            let key = Value::String(core.heap.intern(name)?);
            core.get_table_step(object, key)?
        };
        meta_now_dyn(drv, step)
    })();
    let v = got.map_err(|e| drv.core_mut().host_err(e))?;
    let core = drv.core_mut();
    Stack { core, base }.push(v)
}

#[inline(never)]
fn ctx_push_loaded_core(
    core: &mut Core,
    chunk_name: &[u8],
    bytecode: &[u8],
) -> Result<(), Error> {
    let globals = core.exec.globals;
    let f = crate::bytecode::load::load(core, chunk_name, bytecode, globals)?;
    core.push(Value::Function(f))
        .map_err(|e| core.error_of_err(e))
}
