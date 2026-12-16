//! Threads (C++ `lua_State` per coroutine, `lstate.cpp`), phase 2 lane 4.
//!
//! A thread is an arena object (`Heap::threads`) addressed by a
//! [`ThreadId`]. Its execution state, [`Exec`], is the value stack, the
//! frame stack, the open upvalues and the C-call counters.
//!
//! **The running thread is checked out.** The running thread's `Exec` lives
//! in `Core::exec`, so the interpreter and the libraries address it as
//! `self.exec.stack`, `self.exec.top`, ... at a fixed offset; its arena
//! slot holds an empty `Exec` while it runs. Switching threads
//! (`Core::switch_to`) is one `mem::swap` of the `Exec` per side
//! (docs/luau-safe-vm-call-path.md, 4.4): a few `Vec` headers and
//! integers, never a copy of a stack or a frame.
//!
//! **What a thread roots** (`Thread::trace`, the collector's only view of a
//! parked thread): every stack slot below its live top (the innermost
//! frame's `top` if that is a Lua frame, else `top`, as gc.rs roots the
//! running thread), the closure of every frame, every open upvalue, the
//! thread that resumed it, the error value it died with and its globals.
//! Frame continuations hold no values by rule (see `call::LibCont`).
//! The running thread is rooted by `Core::gc_roots` from `Core::exec`
//! instead, plus its id, so its arena slot is not freed. A parked thread is
//! traversed again in the atomic step (heap.rs `GcRef`), so its stack
//! needs no write barrier.
//!
//! **Accounting.** A thread costs a fixed `THREAD_BYTES` (heap.rs) plus its
//! stack, an external buffer (budget.rs, rule 4): charged when it is
//! created or grows (`ensure_stack`, on the running thread), credited when
//! it is closed (`reset_thread`) or swept.

use std::mem;

use crate::call::{Cont, Exit, Flow, LibCont, Outcome, Wait};
use crate::error::{ErrorKind, Throw, VmResult};
use crate::frames::Pending;
use crate::heap::{Function, Upval};
pub(crate) use crate::value::ThreadId;
use crate::value::{FnId, TableId, UpvalId, Value};
use crate::vm::{Core, Frame, MIN_STACK, MULTRET, WINDOW};

/// Where a thread is in its life (C++ `lua_Status` plus `lua_costatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ThreadStatus {
    /// Created; the function is in slot 0 and has not run.
    #[default]
    Fresh,
    /// Yielded; its top frame is the yielding native.
    Suspended,
    /// The running thread.
    Running,
    /// Resumed another thread and waits for it.
    Normal,
    /// Returned from its function, or was closed.
    Finished,
    /// Died with an uncaught error; the stack is kept as it was.
    Failed(ErrorKind),
}

/// The execution state that moves in and out of the `Core` on a switch.
#[derive(Default)]
pub(crate) struct Exec {
    pub(crate) stack: Vec<Value>,
    pub(crate) top: usize,
    pub(crate) frames: crate::frames::Frames,
    /// Open upvalues, sorted by stack slot.
    pub(crate) open_upvals: Vec<(usize, UpvalId)>,
    pub(crate) pc: usize,
    /// C++ `nCcalls`.
    pub(crate) c_calls: u32,
    /// C++ `baseCcalls`: the thread may yield while `c_calls` is at or
    /// below it.
    pub(crate) base_c_calls: u32,
    /// Times the thread was resumed (`call::Saved`).
    pub(crate) epoch: u32,
    /// `c_calls` at the last resume.
    pub(crate) resume_calls: u32,
    pub(crate) ci_overflow: bool,
    /// C++ `L->gt`: the thread's globals (`setfenv(0, t)` changes them for
    /// this thread only).
    pub(crate) globals: TableId,
}

#[derive(Default)]
pub(crate) struct Thread {
    pub(crate) exec: Exec,
    pub(crate) status: ThreadStatus,
    /// The thread that resumed this one, while it runs or is normal.
    pub(crate) resumer: Option<ThreadId>,
    /// The error a `Failed` thread died with (for `coroutine.close`).
    pub(crate) error: Value,
}

impl Thread {
    /// A swept thread's slot back to a fresh thread's state, returning its
    /// [`Exec`] so the heap can recycle the allocated buffers.
    pub(crate) fn reset(&mut self) -> Exec {
        self.status = ThreadStatus::default();
        self.resumer = None;
        self.error = Value::Nil;
        mem::take(&mut self.exec)
    }

    /// Visits every value this thread roots; see the module comment.
    pub(crate) fn trace(&self, mut visit: impl FnMut(Value)) {
        let exec = &self.exec;
        for &v in exec.stack.iter().take(self.live_top()) {
            visit(v);
        }
        for frame in exec.frames.iter() {
            visit(Value::Function(frame.closure));
        }
        for &(_, id) in &exec.open_upvals {
            visit(Value::UpRef(id));
        }
        if let Some(resumer) = self.resumer {
            visit(Value::Thread(resumer));
        }
        visit(self.error);
        visit(Value::Table(exec.globals));
    }

    /// Where the live part of the stack ends, as `Core::live_stack_top`
    /// (gc.rs): the frame's top for a Lua frame, the current top for a
    /// native one.
    fn live_top(&self) -> usize {
        let exec = &self.exec;
        match exec.frames.last() {
            Some(frame) if frame.has(Frame::LUA) => exec.top.max(frame.top()),
            _ => exec.top,
        }
        .min(exec.stack.len())
    }

    /// Sets the dead slots above the live top to nil (the collector, before
    /// it traces a parked thread).
    pub(crate) fn clear_dead_slots(&mut self) {
        let live = self.live_top();
        if let Some(dead) = self.exec.stack.get_mut(live..) {
            dead.fill(Value::Nil);
        }
    }

    /// Bytes of value stack this thread holds (charged as it grows).
    pub(crate) fn stack_bytes(&self) -> usize {
        self.exec.stack.len().saturating_mul(16)
    }
}

/// C++ `LUAI_MAXCSTACK`: the most values `lua_checkstack` lets a native
/// frame hold.
const MAX_C_STACK: usize = 8000;

/// `lua_costatus`'s names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CoStatus {
    Running,
    Suspended,
    Normal,
    Dead,
}

impl CoStatus {
    pub(crate) fn name(self) -> &'static str {
        match self {
            CoStatus::Running => "running",
            CoStatus::Suspended => "suspended",
            CoStatus::Normal => "normal",
            CoStatus::Dead => "dead",
        }
    }
}

/// Outcome of finishing a thread's base frame inside [`Core::deliver`].
pub(in crate::protocol) enum ThreadFinish {
    /// The resumer's `coroutine.resume` or wrap frame was popped and its
    /// results moved into place; `deliver` continues iteratively with it.
    Popped(Frame, Option<Pending>),
    /// Main thread finished, or a non-resume requester is ready to run.
    Flow(Flow),
}

impl Core {
    /// Swaps the running thread's checked-out state with `id`'s parked
    /// state: one swap of [`Exec`].
    fn swap_exec(&mut self, id: ThreadId) {
        mem::swap(&mut self.exec, &mut self.heap.thread_mut(id).exec);
    }

    /// Parks `from` (`self.current`) and checks `to` out in a single arena pair
    /// lookup.
    #[inline]
    fn switch_to(&mut self, to: ThreadId) {
        let from = self.current;
        if to == from {
            return;
        }
        if let Some((from_thread, to_thread)) = self.heap.thread_pair_mut(from, to) {
            mem::swap(&mut from_thread.exec, &mut self.exec);
            mem::swap(&mut self.exec, &mut to_thread.exec);
            self.current = to;
        } else {
            self.swap_exec(from);
            self.swap_exec(to);
            self.current = to;
        }
    }

    /// A new thread whose stack holds `f` in slot 0 (C++ `lua_newthread`
    /// then `lua_xpush`). Reuses pooled `Exec` buffers when available.
    pub(crate) fn new_coroutine(&mut self, f: Value) -> VmResult<ThreadId> {
        let initial_slots = MIN_STACK.saturating_mul(2);
        let needed = crate::heap::THREAD_BYTES
            .saturating_add(initial_slots.saturating_mul(std::mem::size_of::<Value>()));
        self.heap.check_alloc(needed)?;
        let mut exec = self.heap.take_pooled_exec();
        exec.stack.resize(initial_slots, Value::Nil);
        if let Some(slot) = exec.stack.first_mut() {
            *slot = f;
        }
        exec.top = 1;
        // C++ `lua_newthread`: the creator's globals.
        exec.globals = self.exec.globals;
        let id = self.heap.new_thread(Thread {
            exec,
            status: ThreadStatus::Fresh,
            resumer: None,
            error: Value::Nil,
        })?;
        self.heap.reserve_exec_pool();
        Ok(id)
    }

    /// C++ `lua_costatus` as the running thread sees `co`.
    pub(crate) fn co_status(&self, co: ThreadId) -> CoStatus {
        if co == self.current {
            return CoStatus::Running;
        }
        match self.heap.thread(co).status {
            // C++: a thread with no frames and an empty stack is dead
            // (`coroutine.close` empties it; see `thread_finished`).
            ThreadStatus::Fresh if self.heap.thread(co).exec.top == 0 => CoStatus::Dead,
            ThreadStatus::Fresh | ThreadStatus::Suspended => CoStatus::Suspended,
            ThreadStatus::Normal | ThreadStatus::Running => CoStatus::Normal,
            ThreadStatus::Finished | ThreadStatus::Failed(_) => CoStatus::Dead,
        }
    }

    /// C++ `lua_checkstack(L, n)` for the running thread: may its top
    /// frame push `n` more values?
    fn has_room(&self, n: usize) -> bool {
        let base = self.exec.frames.last().map_or(0, Frame::base);
        n <= MAX_C_STACK && self.exec.top.saturating_sub(base).saturating_add(n) <= MAX_C_STACK
    }

    /// Copies `n` values at `first` of the parked thread `from` to the top
    /// of the running thread's stack: a coroutine's results to the thread
    /// that resumed it, checked as C++ `auxresume` checks them.
    fn push_from_parked(&mut self, from: ThreadId, first: usize, n: usize) -> VmResult<()> {
        if n.saturating_add(1) > MIN_STACK && !self.has_room(n.saturating_add(1)) {
            return Err(self.lib_error("too many results to resume"));
        }
        self.push_parked_values(from, first, n)
    }

    fn push_parked_values(&mut self, from: ThreadId, first: usize, n: usize) -> VmResult<()> {
        let at = self.exec.top;
        self.ensure_stack(at.saturating_add(n).saturating_add(MIN_STACK))?;
        for i in 0..n {
            let v = *self
                .heap
                .thread(from)
                .exec
                .stack
                .get(first.saturating_add(i))
                .unwrap_or(&Value::Nil);
            self.set(at.saturating_add(i), v);
        }
        self.exec.top = at.saturating_add(n);
        Ok(())
    }

    /// Hands `outcome` to the continuation of the native on top (the one
    /// that requested a resume).
    fn ready_requester(&mut self, outcome: Outcome) -> VmResult<Flow> {
        if let Some(top) = self.exec.frames.last()
            && top.has(Frame::CO_RESUME | Frame::CO_WRAP)
        {
            let cont = Cont::Lib(LibCont::Resume(crate::libs::coroutine::ResumeCont::new(
                top.resume_at(),
                top.has(Frame::CO_WRAP),
            )));
            if let Some(pending) = self.exec.frames.top_pending_or_insert() {
                pending.wait = Wait::Ready(cont, outcome);
            }
            return Ok(Flow::Continue);
        }
        let Some(pending) = self.exec.frames.top_pending() else {
            if self.exec.frames.is_empty() {
                return Ok(Flow::Exit(Exit::Returned));
            }
            return Err(self.runtime_error("internal error: a resume without a requester"));
        };
        match mem::take(&mut pending.wait) {
            Wait::Native(cont) => {
                pending.wait = Wait::Ready(cont, outcome);
                Ok(Flow::Continue)
            }
            other => {
                pending.wait = other;
                Err(self.runtime_error("internal error: a resume without a requester"))
            }
        }
    }

    /// C++ `lua_resume(co, L, nargs)` for the `nargs` values at `first` of
    /// the running thread, whose top native frame waits on it. The caller
    /// has checked that `co` is suspended.
    pub(crate) fn resume_thread(
        &mut self,
        co: ThreadId,
        first: usize,
        nargs: usize,
    ) -> VmResult<Flow> {
        let from = self.current;
        let c_calls = self.exec.c_calls;
        if c_calls >= self.limits.max_c_calls {
            let throw = self.throw_string(b"C stack overflow", ErrorKind::Runtime);
            return self.ready_requester(Outcome::Err(throw));
        }
        // C++ `auxresume`'s `lua_checkstack(co, narg)`, in the resumer.
        let exec = &self.heap.thread(co).exec;
        let co_base = exec.frames.last().map_or(0, Frame::base);
        let co_top = exec.top;
        let used = co_top.saturating_sub(co_base);
        if nargs > MAX_C_STACK || used.saturating_add(nargs) > MAX_C_STACK {
            return Err(self.lib_error("too many arguments to resume"));
        }
        let fresh = self.heap.thread(co).status == ThreadStatus::Fresh;
        self.heap.thread_mut(from).status = ThreadStatus::Normal;
        {
            let thread = self.heap.thread_mut(co);
            thread.status = ThreadStatus::Running;
            thread.resumer = Some(from);
        }
        self.switch_to(co);
        self.exec.c_calls = c_calls.saturating_add(1);
        self.exec.base_c_calls = self.exec.c_calls;
        self.exec.resume_calls = self.exec.c_calls;
        self.exec.epoch = self.exec.epoch.wrapping_add(1);
        self.push_parked_values(from, first, nargs)?;
        // `lua_xmove`: the arguments leave the resumer, whose results will
        // land where they were.
        self.heap.thread_mut(from).exec.top = first;
        if fresh {
            // C++ `lua_resume` on a thread with no frames calls the value
            // below the arguments: slot 0 for a new coroutine, the last
            // result for one whose results did not fit its resumer.
            let func = co_top.saturating_sub(1);
            self.push_call(func, nargs, MULTRET, crate::call::CallMode::Plain)?;
            if let Some(frame) = self.exec.frames.first_mut() {
                frame.set(Frame::THREAD_BASE);
            }
            return Ok(Flow::Continue);
        }
        self.complete_yield(nargs)
    }

    /// `complete_yield` for a host resume of the main thread: `Some` when
    /// that already ended the run.
    pub(crate) fn complete_yield_from_host(&mut self, n: usize) -> VmResult<Option<Exit>> {
        match self.complete_yield(n)? {
            Flow::Exit(exit) => Ok(Some(exit)),
            Flow::Inline | Flow::Continue => Ok(None),
        }
    }

    /// The thread resumes after `coroutine.yield`: the `n` values on top
    /// are the yield's results.
    fn complete_yield(&mut self, n: usize) -> VmResult<Flow> {
        // A host function that yielded with a continuation: it runs now,
        // with the resume values on top of its frame.
        if let Some(pending) = self.exec.frames.top_pending()
            && matches!(pending.wait, Wait::YieldThen(_))
            && let Wait::YieldThen(cont) = mem::take(&mut pending.wait)
        {
            pending.wait = Wait::Ready(cont, Outcome::Ok);
            return Ok(Flow::Continue);
        }
        let Some((done, pending)) = self.exec.frames.pop() else {
            return Ok(Flow::Exit(Exit::Returned));
        };
        let first = self.exec.top.saturating_sub(n);
        self.move_results(done.func(), first, n, done.nresults())?;
        self.deliver(done, pending)
    }

    /// C++ `lua_yield` for the top `n` values; the native on top is
    /// `coroutine.yield` or a host function, and the thread may yield.
    /// `cont`, if any, runs when the thread is resumed.
    pub(crate) fn yield_thread(&mut self, n: usize, cont: Option<Cont>) -> VmResult<Flow> {
        let first = self.exec.top.saturating_sub(n);
        if let Some(pending) = self.exec.frames.top_pending_or_insert() {
            pending.wait = match cont {
                Some(cont) => Wait::YieldThen(cont),
                None => Wait::Yield,
            };
        }
        let co = self.current;
        let Some(resumer) = self.heap.thread(co).resumer else {
            // The main thread yields to the host (`Vm::resume`).
            self.heap.thread_mut(co).status = ThreadStatus::Suspended;
            return Ok(Flow::Exit(Exit::Yielded { first, n }));
        };
        {
            let thread = self.heap.thread_mut(co);
            thread.status = ThreadStatus::Suspended;
            thread.resumer = None;
        }
        self.switch_to(resumer);
        self.heap.thread_mut(resumer).status = ThreadStatus::Running;
        self.push_from_parked(co, first, n)?;
        // `lua_xmove`: the yielded values leave the coroutine.
        self.heap.thread_mut(co).exec.top = first;
        // `coroutine.resume` or a wrap function: it completes here, its
        // continuation read where it lies (docs/luau-safe-vm-register-
        // window.md, 4.8). Only after a yield: this runs outside `deliver`,
        // so completing it cannot nest (a finished coroutine's resumer is
        // reached from `deliver`, and takes `ready_requester`).
        if let Some(top) = self.exec.frames.last()
            && top.has(Frame::CO_RESUME | Frame::CO_WRAP)
        {
            return self.resume_returned(top.resume_at(), top.has(Frame::CO_WRAP));
        }
        if let Some(pending) = self.exec.frames.top_pending()
            && let Wait::Native(Cont::Lib(LibCont::Resume(cont))) = &pending.wait
        {
            let (at, wrap) = cont.parts();
            return self.resume_returned(at, wrap);
        }
        self.ready_requester(Outcome::Ok)
    }

    /// Fast `CALL` of `coroutine.resume` (`wrap == false`) or a `coroutine.wrap`
    /// closure (`wrap == true`) directly from the Lua dispatch loop: pushes the
    /// normal `resume`/`wrap` native frame on the caller (preserving `debug.info`
    /// and `debug.traceback`), transfers arguments directly into the target
    /// coroutine's stack, switches threads, and returns `(target_lua_frame, pc)`.
    /// Returns `None` without mutating state on any edge case (dead/running/normal
    /// thread, non-thread arg, `c_calls` / call-depth / `MAX_C_STACK` / stack
    /// growth / OOM / vararg fresh body / `YieldThen`), letting the slow path run.
    #[inline(never)]
    pub(in crate::protocol) fn enter_co_resume(
        &mut self,
        (callee, id, nargs, nresults): (usize, FnId, usize, i32),
        savedpc: usize,
        wrap: bool,
    ) -> Option<(Frame, usize)> {
        if self.exec.frames.len().saturating_add(1) >= self.limits.max_calls {
            return None;
        }
        let c_calls = self.exec.c_calls;
        if c_calls >= self.limits.max_c_calls {
            return None;
        }
        let base = callee.saturating_add(1);
        let (co, first, co_nargs) = if wrap {
            let Function::Native(native) = self.heap.function(id) else {
                return None;
            };
            let Some(&Value::Thread(co)) = native.upvals.first() else {
                return None;
            };
            (co, base, nargs)
        } else {
            if nargs < 1 {
                return None;
            }
            let Value::Thread(co) = self.get(base) else {
                return None;
            };
            (co, base.saturating_add(1), nargs.saturating_sub(1))
        };
        let from = self.current;
        if co == from {
            return None;
        }
        let argtop = base.saturating_add(nargs);
        let from_need = argtop.saturating_add(MIN_STACK);
        if from_need > self.exec.stack.len() || from_need > self.limits.max_stack_slots {
            return None;
        }
        let co_status = self.heap.thread(co).status;
        match co_status {
            ThreadStatus::Suspended => {
                let co_thread = self.heap.thread(co);
                let (co_lua, co_yield) = co_thread.exec.frames.top_two()?;
                if !co_lua.has(Frame::LUA) || co_lua.has(Frame::PENDING) {
                    return None;
                }
                if co_yield.has(Frame::LUA)
                    || co_yield.has(Frame::BOUNDARY)
                    || co_yield.has(Frame::THREAD_BASE)
                {
                    return None;
                }
                if !co_yield.has(Frame::YIELDING) {
                    let pending = co_thread.exec.frames.top_pending_ref()?;
                    if !matches!(pending.wait, Wait::Yield) || pending.restore.is_some() {
                        return None;
                    }
                }
                let co_base = co_yield.base();
                let co_top = co_thread.exec.top;
                let used = co_top.saturating_sub(co_base);
                if co_nargs > MAX_C_STACK || used.saturating_add(co_nargs) > MAX_C_STACK {
                    return None;
                }
                let y_func = co_yield.func();
                let y_nresults = co_yield.nresults();
                let co_lua = *co_lua;
                let co_need_push = co_top.saturating_add(co_nargs).saturating_add(MIN_STACK);
                let co_need_res = usize::try_from(y_nresults)
                    .map_or(y_func.saturating_add(co_nargs), |w| {
                        y_func.saturating_add(w)
                    });
                let co_need = co_need_push.max(co_need_res);
                let co_window = co_lua.base().saturating_add(WINDOW);
                if co_need > self.limits.max_stack_slots
                    || co_need.max(co_window) > co_thread.exec.stack.len()
                {
                    return None;
                }
                // Commit on `from`: save caller pc, push flagged resume/wrap
                // frame with no `Pending` allocation.
                if let Some(caller) = self.exec.frames.last_mut()
                    && caller.has(Frame::LUA)
                {
                    caller.set_savedpc(savedpc);
                }
                let flag = if wrap {
                    Frame::CO_WRAP
                } else {
                    Frame::CO_RESUME
                };
                self.exec.frames.push(Frame::native_flagged(
                    callee, base, from_need, nresults, id, nargs, flag, first,
                ));
                self.exec.top = first;
                // Transfer arguments straight into `co`'s yield result slots
                // and swap `Exec` between `from` and `co` in one pair lookup.
                let Core {
                    exec,
                    heap,
                    current,
                    ..
                } = self;
                let (from_thread, co_thread) = heap.thread_pair_mut(from, co)?;
                let src_stack = &mut exec.stack;
                let dst_stack = &mut co_thread.exec.stack;
                if let Ok(want) = usize::try_from(y_nresults) {
                    if want == 1 {
                        let v = if co_nargs >= 1 {
                            *src_stack.get(first).unwrap_or(&Value::Nil)
                        } else {
                            Value::Nil
                        };
                        if let Some(slot) = dst_stack.get_mut(y_func) {
                            *slot = v;
                        }
                    } else if want > 1 {
                        let copy = co_nargs.min(want);
                        for i in 0..copy {
                            let v = *src_stack
                                .get(first.saturating_add(i))
                                .unwrap_or(&Value::Nil);
                            if let Some(slot) = dst_stack.get_mut(y_func.saturating_add(i)) {
                                *slot = v;
                            }
                        }
                        if let Some(tail) = dst_stack
                            .get_mut(y_func.saturating_add(copy)..y_func.saturating_add(want))
                        {
                            tail.fill(Value::Nil);
                        }
                    }
                    co_thread.exec.top = co_lua.top();
                } else {
                    for i in 0..co_nargs {
                        let v = *src_stack
                            .get(first.saturating_add(i))
                            .unwrap_or(&Value::Nil);
                        if let Some(slot) = dst_stack.get_mut(y_func.saturating_add(i)) {
                            *slot = v;
                        }
                    }
                    co_thread.exec.top = y_func.saturating_add(co_nargs);
                }
                if co_nargs > 0
                    && let Some(consumed) = src_stack.get_mut(first..first.saturating_add(co_nargs))
                {
                    consumed.fill(Value::Nil);
                }
                co_thread.exec.frames.pop();
                let next_c = c_calls.saturating_add(1);
                co_thread.exec.c_calls = next_c;
                co_thread.exec.base_c_calls = next_c;
                co_thread.exec.resume_calls = next_c;
                co_thread.exec.epoch = co_thread.exec.epoch.wrapping_add(1);
                co_thread.status = ThreadStatus::Running;
                co_thread.resumer = Some(from);
                from_thread.status = ThreadStatus::Normal;
                mem::swap(&mut from_thread.exec, exec);
                mem::swap(exec, &mut co_thread.exec);
                *current = co;
                Some((co_lua, co_lua.savedpc()))
            }
            ThreadStatus::Fresh => {
                if 1usize >= self.limits.max_calls {
                    return None;
                }
                let co_thread = self.heap.thread(co);
                if co_thread.exec.top != 1 || !co_thread.exec.frames.is_empty() {
                    return None;
                }
                if co_nargs > MAX_C_STACK || 1usize.saturating_add(co_nargs) > MAX_C_STACK {
                    return None;
                }
                let Value::Function(co_fn) = *co_thread.exec.stack.first()? else {
                    return None;
                };
                let co_stack_len = co_thread.exec.stack.len();
                let Function::Lua(co_lua_cl) = self.heap.function(co_fn) else {
                    return None;
                };
                let co_proto_id = co_lua_cl.proto_id;
                let co_proto = self.heap.proto(co_proto_id);
                if co_proto.is_vararg {
                    return None;
                }
                let numparams = usize::from(co_proto.numparams);
                let maxstack = usize::from(co_proto.maxstacksize);
                let argtop_co = 1usize.saturating_add(co_nargs.max(numparams));
                let need = argtop_co
                    .saturating_add(numparams)
                    .saturating_add(maxstack)
                    .saturating_add(MIN_STACK);
                if need > self.limits.max_stack_slots {
                    return None;
                }
                let push_need = 1usize.saturating_add(co_nargs).saturating_add(MIN_STACK);
                let after_push = if push_need > co_stack_len {
                    crate::vm::grown_len(co_stack_len, push_need, self.limits.max_stack_slots)
                } else {
                    co_stack_len
                };
                let physical = need.max(1usize.saturating_add(WINDOW));
                let grown = if physical > after_push {
                    crate::vm::grown_len(
                        after_push,
                        physical,
                        self.limits.max_stack_slots.saturating_add(WINDOW),
                    )
                } else {
                    after_push
                };
                let extra_bytes = grown.saturating_sub(co_stack_len).saturating_mul(16);
                if extra_bytes > 0 {
                    if !self.heap.budget.would_fit(extra_bytes) {
                        return None;
                    }
                    if self.heap.charge_external(extra_bytes).is_err() {
                        return None;
                    }
                }
                // Commit on `from`: save caller pc, push flagged resume/wrap frame.
                if let Some(caller) = self.exec.frames.last_mut()
                    && caller.has(Frame::LUA)
                {
                    caller.set_savedpc(savedpc);
                }
                let flag = if wrap {
                    Frame::CO_WRAP
                } else {
                    Frame::CO_RESUME
                };
                self.exec.frames.push(Frame::native_flagged(
                    callee, base, from_need, nresults, id, nargs, flag, first,
                ));
                self.exec.top = first;
                let frame_top = 1usize.saturating_add(maxstack);
                let mut frame = Frame::lua(0, 1, frame_top, MULTRET, co_fn, co_proto_id);
                frame.set(Frame::THREAD_BASE);
                let Core {
                    exec,
                    heap,
                    current,
                    ..
                } = self;
                let (from_thread, co_thread) = heap.thread_pair_mut(from, co)?;
                let src_stack = &mut exec.stack;
                let dst_stack = &mut co_thread.exec.stack;
                if grown > co_stack_len {
                    dst_stack.resize(grown, Value::Nil);
                }
                let copy = co_nargs.min(numparams);
                for i in 0..copy {
                    let v = *src_stack
                        .get(first.saturating_add(i))
                        .unwrap_or(&Value::Nil);
                    if let Some(slot) = dst_stack.get_mut(1usize.saturating_add(i)) {
                        *slot = v;
                    }
                }
                if co_nargs > 0
                    && let Some(consumed) = src_stack.get_mut(first..first.saturating_add(co_nargs))
                {
                    consumed.fill(Value::Nil);
                }
                let nil_end = frame_top.min(co_stack_len);
                if let Some(tail) = dst_stack.get_mut(1usize.saturating_add(copy)..nil_end) {
                    tail.fill(Value::Nil);
                }
                co_thread.exec.frames.push(frame);
                co_thread.exec.top = frame_top;
                let next_c = c_calls.saturating_add(1);
                co_thread.exec.c_calls = next_c;
                co_thread.exec.base_c_calls = next_c;
                co_thread.exec.resume_calls = next_c;
                co_thread.exec.epoch = co_thread.exec.epoch.wrapping_add(1);
                co_thread.status = ThreadStatus::Running;
                co_thread.resumer = Some(from);
                from_thread.status = ThreadStatus::Normal;
                mem::swap(&mut from_thread.exec, exec);
                mem::swap(exec, &mut co_thread.exec);
                *current = co;
                Some((frame, 0))
            }
            _ => None,
        }
    }

    /// Fast `CALL` of `coroutine.yield` directly from the Lua dispatch loop:
    /// pushes the normal `yield` native frame with `Frame::YIELDING` on `self`
    /// (preserving `debug.info`/`debug.traceback` while suspended without
    /// touching the pending stack), copies yielded values directly into the
    /// resumer's result slots, pops the resumer's `resume`/`wrap` frame,
    /// switches threads in one arena pair lookup, and returns
    /// `(resumer_lua_frame, pc)`.
    #[inline(never)]
    pub(in crate::protocol) fn enter_co_yield(
        &mut self,
        (callee, id, nargs, nresults): (usize, FnId, usize, i32),
        savedpc: usize,
    ) -> Option<(Frame, usize)> {
        if !self.yieldable() {
            return None;
        }
        if self.exec.frames.len().saturating_add(1) >= self.limits.max_calls {
            return None;
        }
        let co = self.current;
        let resumer = self.heap.thread(co).resumer?;
        if resumer == co {
            return None;
        }
        let y_base = callee.saturating_add(1);
        let y_argtop = y_base.saturating_add(nargs);
        let y_need = y_argtop.saturating_add(MIN_STACK);
        if y_need > self.exec.stack.len() || y_need > self.limits.max_stack_slots {
            return None;
        }
        let resumer_thread = self.heap.thread(resumer);
        let (resumer_lua, resumer_resume) = resumer_thread.exec.frames.top_two()?;
        if !resumer_lua.has(Frame::LUA) || resumer_lua.has(Frame::PENDING) {
            return None;
        }
        if resumer_resume.has(Frame::LUA)
            || resumer_resume.has(Frame::BOUNDARY)
            || resumer_resume.has(Frame::THREAD_BASE)
        {
            return None;
        }
        let wrap = if resumer_resume.has(Frame::CO_RESUME | Frame::CO_WRAP) {
            resumer_resume.has(Frame::CO_WRAP)
        } else {
            let pending = resumer_thread.exec.frames.top_pending_ref()?;
            if pending.restore.is_some() {
                return None;
            }
            let Wait::Native(Cont::Lib(LibCont::Resume(cont))) = &pending.wait else {
                return None;
            };
            cont.parts().1
        };
        let r_top = resumer_thread.exec.top;
        let need_c = nargs.saturating_add(1);
        if need_c > MIN_STACK {
            let r_base = resumer_resume.base();
            if need_c > MAX_C_STACK
                || r_top.saturating_sub(r_base).saturating_add(need_c) > MAX_C_STACK
            {
                return None;
            }
        }
        let r_func = resumer_resume.func();
        let r_nresults = resumer_resume.nresults();
        let resumer_lua = *resumer_lua;
        let r_need_push = r_top.saturating_add(nargs).saturating_add(MIN_STACK);
        let out_n = if wrap { nargs } else { nargs.saturating_add(1) };
        let r_need_res = usize::try_from(r_nresults)
            .map_or(r_func.saturating_add(out_n), |w| r_func.saturating_add(w));
        let r_need = r_need_push.max(r_need_res);
        let r_window = resumer_lua.base().saturating_add(WINDOW);
        if r_need > self.limits.max_stack_slots
            || r_need.max(r_window) > resumer_thread.exec.stack.len()
        {
            return None;
        }
        // Commit on `co`: save Lua frame pc, push `yield` frame with
        // `Frame::YIELDING` (no `Pending` push).
        if let Some(caller) = self.exec.frames.last_mut()
            && caller.has(Frame::LUA)
        {
            caller.set_savedpc(savedpc);
        }
        self.exec.frames.push(Frame::native_flagged(
            callee,
            y_base,
            y_need,
            nresults,
            id,
            nargs,
            Frame::YIELDING,
            0,
        ));
        self.exec.top = y_base;
        // Transfer yielded values directly into `resumer`'s result slots and
        // swap `Exec` in one arena pair lookup.
        let Core {
            exec,
            heap,
            current,
            ..
        } = self;
        let (co_thread, resumer_thread) = heap.thread_pair_mut(co, resumer)?;
        let src_stack = &mut exec.stack;
        let dst_stack = &mut resumer_thread.exec.stack;
        if let Ok(want) = usize::try_from(r_nresults) {
            if !wrap {
                if want >= 1 {
                    if let Some(slot) = dst_stack.get_mut(r_func) {
                        *slot = Value::Boolean(true);
                    }
                    let dst0 = r_func.saturating_add(1);
                    let copy = nargs.min(want.saturating_sub(1));
                    for i in 0..copy {
                        let v = *src_stack
                            .get(y_base.saturating_add(i))
                            .unwrap_or(&Value::Nil);
                        if let Some(slot) = dst_stack.get_mut(dst0.saturating_add(i)) {
                            *slot = v;
                        }
                    }
                    if let Some(tail) =
                        dst_stack.get_mut(dst0.saturating_add(copy)..r_func.saturating_add(want))
                    {
                        tail.fill(Value::Nil);
                    }
                }
            } else if want == 1 {
                let v = if nargs >= 1 {
                    *src_stack.get(y_base).unwrap_or(&Value::Nil)
                } else {
                    Value::Nil
                };
                if let Some(slot) = dst_stack.get_mut(r_func) {
                    *slot = v;
                }
            } else if want > 1 {
                let copy = nargs.min(want);
                for i in 0..copy {
                    let v = *src_stack
                        .get(y_base.saturating_add(i))
                        .unwrap_or(&Value::Nil);
                    if let Some(slot) = dst_stack.get_mut(r_func.saturating_add(i)) {
                        *slot = v;
                    }
                }
                if let Some(tail) =
                    dst_stack.get_mut(r_func.saturating_add(copy)..r_func.saturating_add(want))
                {
                    tail.fill(Value::Nil);
                }
            }
            resumer_thread.exec.top = resumer_lua.top();
        } else if !wrap {
            if let Some(slot) = dst_stack.get_mut(r_func) {
                *slot = Value::Boolean(true);
            }
            let dst0 = r_func.saturating_add(1);
            for i in 0..nargs {
                let v = *src_stack
                    .get(y_base.saturating_add(i))
                    .unwrap_or(&Value::Nil);
                if let Some(slot) = dst_stack.get_mut(dst0.saturating_add(i)) {
                    *slot = v;
                }
            }
            resumer_thread.exec.top = dst0.saturating_add(nargs);
        } else {
            for i in 0..nargs {
                let v = *src_stack
                    .get(y_base.saturating_add(i))
                    .unwrap_or(&Value::Nil);
                if let Some(slot) = dst_stack.get_mut(r_func.saturating_add(i)) {
                    *slot = v;
                }
            }
            resumer_thread.exec.top = r_func.saturating_add(nargs);
        }
        if nargs > 0
            && let Some(consumed) = src_stack.get_mut(y_base..y_base.saturating_add(nargs))
        {
            consumed.fill(Value::Nil);
        }
        resumer_thread.exec.frames.pop();
        resumer_thread.status = ThreadStatus::Running;
        co_thread.status = ThreadStatus::Suspended;
        co_thread.resumer = None;
        mem::swap(&mut co_thread.exec, exec);
        mem::swap(exec, &mut resumer_thread.exec);
        *current = resumer;
        Some((resumer_lua, resumer_lua.savedpc()))
    }

    /// The running thread's function returned its results to `func ..`.
    /// When the resumer is waiting on `coroutine.resume` or a wrap closure,
    /// pops its frame and moves its results into place so [`Core::deliver`]
    /// continues iteratively without recursing on the Rust stack.
    pub(in crate::protocol) fn finish_thread_step(
        &mut self,
        func: usize,
    ) -> VmResult<ThreadFinish> {
        let co = self.current;
        let n = self.exec.top.saturating_sub(func);
        let Some(resumer) = self.heap.thread(co).resumer else {
            self.heap.thread_mut(co).status = ThreadStatus::Finished;
            return Ok(ThreadFinish::Flow(Flow::Exit(Exit::Finished)));
        };
        self.heap.thread_mut(co).resumer = None;
        self.switch_to(resumer);
        self.heap.thread_mut(resumer).status = ThreadStatus::Running;
        if let Err(throw) = self.push_from_parked(co, func, n) {
            // C++ leaves the results on the coroutine, whose status is then
            // `LUA_OK` with no frames: suspended until they are gone.
            self.heap.thread_mut(co).status = ThreadStatus::Fresh;
            return Err(throw);
        }
        // C++ moves the results out, leaving the dead thread empty. Release
        // its stack back to the pool right away (keeping `globals`) and
        // credit its external bytes so short-lived coroutines do not hold
        // dead stack debt until the next sweep.
        let recycled = {
            let thread = self.heap.thread_mut(co);
            thread.status = ThreadStatus::Finished;
            thread.exec.top = 0;
            if thread.exec.frames.is_empty() && thread.exec.open_upvals.is_empty() {
                let exec = mem::take(&mut thread.exec);
                thread.exec.globals = exec.globals;
                Some(exec)
            } else {
                None
            }
        };
        if let Some(exec) = recycled {
            self.heap
                .credit_external(exec.stack.len().saturating_mul(16));
            self.heap.recycle_exec(exec);
        }
        let resume_parts = if let Some(top) = self.exec.frames.last()
            && top.has(Frame::CO_RESUME | Frame::CO_WRAP)
        {
            Some((top.resume_at(), top.has(Frame::CO_WRAP)))
        } else if let Some(pending) = self.exec.frames.top_pending()
            && let Wait::Native(Cont::Lib(LibCont::Resume(cont))) = &pending.wait
        {
            Some(cont.parts())
        } else {
            None
        };
        if let Some((at, wrap)) = resume_parts {
            let count = self.exec.top.saturating_sub(at);
            let Some((done, pending)) = self.exec.frames.pop() else {
                return Ok(ThreadFinish::Flow(Flow::Exit(Exit::Returned)));
            };
            let res_func = done.func();
            if wrap {
                self.move_results(res_func, at, count, done.nresults())?;
            } else {
                self.copy_slots(at, res_func.saturating_add(1), count);
                self.set(res_func, Value::Boolean(true));
                self.finish_results_in_place(res_func, count.saturating_add(1), done.nresults())?;
            }
            return Ok(ThreadFinish::Popped(done, pending));
        }
        self.ready_requester(Outcome::Ok).map(ThreadFinish::Flow)
    }

    /// An error no frame of the running coroutine catches: it dies, and its
    /// resumer's request gets the error. The dead thread's stack is kept as
    /// it was (C++ keeps it for `debug.traceback(co)`).
    pub(crate) fn thread_failed(&mut self, throw: Throw) -> VmResult<()> {
        let co = self.current;
        let Some(resumer) = self.heap.thread(co).resumer else {
            return Err(throw);
        };
        {
            let thread = self.heap.thread_mut(co);
            thread.status = ThreadStatus::Failed(throw.kind);
            thread.resumer = None;
            thread.error = throw.value;
        }
        self.switch_to(resumer);
        self.heap.thread_mut(resumer).status = ThreadStatus::Running;
        self.ready_requester(Outcome::Err(throw)).map(drop)
    }

    /// C++ `lua_resetthread` on a parked thread: closes its open upvalues
    /// and empties it.
    pub(crate) fn reset_thread(&mut self, co: ThreadId) {
        let exec = mem::take(&mut self.heap.thread_mut(co).exec);
        self.heap.thread_mut(co).exec.globals = exec.globals;
        for &(slot, id) in &exec.open_upvals {
            let v = *exec.stack.get(slot).unwrap_or(&Value::Nil);
            self.heap.set_upval(id, Upval::Closed(v));
        }
        self.heap
            .credit_external(exec.stack.len().saturating_mul(16));
        self.heap.recycle_exec(exec);
        let thread = self.heap.thread_mut(co);
        thread.status = ThreadStatus::Finished;
        thread.resumer = None;
        thread.error = Value::Nil;
    }
}
