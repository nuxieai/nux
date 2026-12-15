//! The interpreter loop (C++ `luau_execute`, `lvmexecute.cpp`).
//!
//! One `match` per instruction over verified code. Each opcode follows the
//! C++ case; the comments name the deviations. `FASTCALL*` run the
//! builtin's fast body under `safeenv` and skip the `CALL` that follows
//! (`fastcall.rs`), as upstream does.
//!
//! `self.exec.pc` is kept equal to the running frame's `savedpc` (the index
//! after the current instruction word), so an error raised anywhere below
//! can name the line, and a frame pushed above can record where to resume.
//!
//! **Calls do not recurse** (`call.rs`). `CALL` pushes the callee's frame
//! and re-dispatches; `RETURN` pops and hands the results back
//! (`Core::deliver`). An instruction that needs a metamethod pushes the
//! metamethod's call with a [`Finish`] on its own frame and re-dispatches;
//! when the call returns, [`Core::finish_op`] completes the instruction and
//! the frame continues at the next one (C++ `luau_finishop`, which upstream
//! needs only after a yield).

use std::sync::atomic::AtomicU16;

use crate::bytecode::{insn_a, insn_b, insn_c, insn_d, insn_e, insn_op, op};
use crate::call::{CallMode, Exit, Flow, Wait};
use crate::error::VmResult;
use crate::heap::{Function, LuaClosure, Upval, Upvals};
use crate::hosted::Dispatch;
use crate::meta::{Arith, ConcatStep, Meta, MetaCall, Post};
use crate::native::NativeFn;
use crate::table::TM_FLAG_NAMECALL;
use crate::value::{FnId, LU_TAG_ITERATOR, ProtoId, StrId, TableId, UdId, Value};
use crate::vm::{Core, Frame, MIN_STACK, WINDOW};

/// The rest of an instruction that waits on a metamethod call: where its
/// frame continues and what it does with the result.
pub(crate) struct Finish {
    pub(crate) kind: FinishKind,
    /// Applied to the call's first result first.
    pub(crate) post: Post,
    /// The instruction after this one.
    pub(crate) pc: usize,
    /// Caller's `exec.top` before the metamethod call (preserves narrowed
    /// multiret `top` across `NAMECALL`/`GETTABLE*` before `CALL B=0`).
    pub(crate) saved_top: usize,
}

pub(crate) enum FinishKind {
    /// Store the result in register `a`.
    Store(u8),
    /// `__newindex`: no result.
    Discard,
    /// A conditional jump: to `target` when the result's truth is `want`.
    Branch { want: bool, target: usize },
    /// `CONCAT`: the result goes to `slot`, then the rest of the operands.
    Concat {
        a: u8,
        b: u8,
        slot: usize,
        total: usize,
        last: usize,
    },
    /// `NAMECALL` through `__index`: the method goes to `a`; nil is an error
    /// naming the constant `key`.
    NameCall { a: u8, key: u32 },
    /// `GETIMPORT`: `done` of the path's names are resolved.
    Import { a: u8, aux: u32, done: u32 },
    /// `FORGPREP` after `__iter`.
    IterPrep { a: u8 },
    /// `FORGLOOP` after the iterator call: to `target` unless it ended.
    ForGLoop { a: u8, target: usize },
}

/// The constant index of `GETIMPORT`'s `i`th name.
fn import_key(aux: u32, i: u32) -> u32 {
    match i {
        0 => (aux >> 20) & 1023,
        1 => (aux >> 10) & 1023,
        _ => aux & 1023,
    }
}

const CAPTURE_VAL: u8 = 0;
const CAPTURE_REF: u8 = 1;

#[inline]
fn jump(pc: usize, offset: i32) -> usize {
    pc.wrapping_add_signed(offset as isize)
}

#[inline]
fn number(v: Value) -> f64 {
    match v {
        Value::Number(n) => n,
        _ => 0.0,
    }
}

#[inline(always)]
fn vector_component_id(vec_keys: [StrId; 6], v: [f32; 3], key: StrId) -> Option<f64> {
    let [kx, k_upper_x, ky, k_upper_y, kz, k_upper_z] = vec_keys;
    let [vx, vy, vz] = v;
    if key == kx || key == k_upper_x {
        Some(f64::from(vx))
    } else if key == ky || key == k_upper_y {
        Some(f64::from(vy))
    } else if key == kz || key == k_upper_z {
        Some(f64::from(vz))
    } else {
        None
    }
}

impl Core {
    /// The `GETTABLEKS` vector fast path (C++ `lvmexecute.cpp`): a
    /// one-letter key `x`, `y` or `z`, either case, is that component.
    #[inline]
    pub(crate) fn vector_component(&self, v: [f32; 3], key: Value) -> Option<f64> {
        let Value::String(key) = key else {
            return None;
        };
        vector_component_id(self.vec_keys, v, key)
    }

    /// The `GETTABLEKS` direct-field read: `Some` when `ud`'s tag has
    /// direct fields and the host has one named `key` for it.
    #[inline]
    pub(crate) fn direct_field(
        &self,
        host: &mut dyn Dispatch,
        ud: UdId,
        key: Value,
    ) -> Option<Value> {
        if self.direct_field_tags == 0 {
            return None;
        }
        let Value::String(key) = key else {
            return None;
        };
        let data = self.heap.userdata(ud);
        let bit = 1u128.checked_shl(u32::from(data.tag))?;
        if self.direct_field_tags & bit == 0 {
            return None;
        }
        host.direct_field(data.tag, data.key, self.heap.str_bytes(key))
            .map(Value::Number)
    }

    /// Makes `GETTABLEKS` ask the host for direct fields of userdata with
    /// `tag` (below `UTAG_LIMIT`).
    pub(crate) fn mark_direct_field_tag(&mut self, tag: u8) {
        if let Some(bit) = 1u128.checked_shl(u32::from(tag)) {
            self.direct_field_tags |= bit;
        }
    }
}

impl Core {
    fn closure_env(&self, id: FnId) -> TableId {
        match self.heap.function(id) {
            Function::Lua(c) => c.env,
            Function::Native(_) => self.exec.globals,
        }
    }

    /// The raw upvalue slot `i` of a Lua closure (a value or `UpRef`).
    fn closure_upval_raw(&self, id: FnId, i: usize) -> Value {
        match self.heap.function(id) {
            Function::Lua(c) => c.upvals.get(i).copied().unwrap_or_default(),
            Function::Native(_) => Value::Nil,
        }
    }

    fn closure_upval_slot(&mut self, id: FnId, i: usize) -> Option<&mut Value> {
        match self.heap.function_mut(id) {
            Function::Lua(c) => c.upvals.get_mut(i),
            Function::Native(_) => None,
        }
    }

    /// "attempt to call missing method 'name' of type" (C++ `luaG_callerror`
    /// after a NAMECALL).
    fn missing_method(&mut self, receiver: Value, key: Value) -> crate::error::Throw {
        let Value::String(name) = key else {
            return self.runtime_error("invalid method name");
        };
        let tn = self.obj_type_name(receiver);
        let name = crate::vm::c_lossy(self.heap.str_bytes(name));
        self.runtime_error(format!("attempt to call missing method '{name}' of {tn}"))
    }

    /// Pushes a metamethod call for an instruction of the running Lua frame
    /// and leaves `kind` to finish it.
    pub(crate) fn push_meta(
        &mut self,
        call: MetaCall,
        kind: FinishKind,
        pc: usize,
    ) -> VmResult<()> {
        let saved_top = self.exec.top;
        let at = self.scratch();
        let nargs = call.nargs.min(call.args.len());
        self.ensure_stack(
            at.saturating_add(1)
                .saturating_add(nargs)
                .saturating_add(MIN_STACK),
        )?;
        self.set(at, call.f);
        for (i, &v) in call.args.iter().take(nargs).enumerate() {
            self.set(at.saturating_add(1).saturating_add(i), v);
        }
        self.exec.top = at.saturating_add(1).saturating_add(nargs);
        self.wait_then_call(
            Finish {
                kind,
                post: call.post,
                pc,
                saved_top,
            },
            at,
            nargs,
            call.nresults,
            CallMode::Counted,
        )
    }

    /// Leaves `finish` on the running Lua frame (its pending entry, pushed
    /// before the callee's own) and pushes the call it waits on. If the
    /// push fails the error unwinds this frame, entry and all.
    fn wait_then_call(
        &mut self,
        finish: Finish,
        func: usize,
        nargs: usize,
        nresults: i32,
        mode: CallMode,
    ) -> VmResult<()> {
        if let Some(pending) = self.exec.frames.top_pending_or_insert() {
            pending.wait = Wait::Op(finish);
        }
        self.push_call(func, nargs, nresults, mode)
    }

    /// `GETIMPORT`'s path from name `from` on, starting at `v`: the value,
    /// or the metamethod call that is needed and the names done after it.
    fn import_steps(
        &mut self,
        k: &[Value],
        aux: u32,
        from: u32,
        mut v: Value,
    ) -> VmResult<Result<Value, (MetaCall, u32)>> {
        let count = aux >> 30;
        for i in from..count {
            let key = k
                .get(import_key(aux, i) as usize)
                .copied()
                .unwrap_or_default();
            match self.get_table_step(v, key)? {
                Meta::Done(next) => v = next,
                Meta::Call(call) => return Ok(Err((call, i.saturating_add(1)))),
            }
        }
        Ok(Ok(v))
    }

    /// Completes the instruction of the Lua frame on top, whose metamethod
    /// call returned its first result to `func` (C++ `luau_finishop`).
    pub(crate) fn finish_op(&mut self, finish: Finish, func: usize) -> VmResult<Flow> {
        let result = self.get(func);
        let Some(frame) = self.exec.frames.last() else {
            return Ok(Flow::Exit(Exit::Returned));
        };
        let (base, savedpc) = (frame.base(), frame.savedpc());
        let proto_id = frame.proto();
        let protos = std::sync::Arc::clone(self.heap.proto_table());
        let proto = proto_id.map(|id| protos.get(id));
        self.exec.top = finish.saved_top;
        // Errors below name the waiting instruction.
        self.exec.pc = savedpc;
        let v = self.apply_post(finish.post, result)?;
        let reg = |r: u8| base.saturating_add(usize::from(r));
        let mut next = finish.pc;
        match finish.kind {
            FinishKind::Store(a) => self.set(reg(a), v),
            FinishKind::Discard => {}
            FinishKind::Branch { want, target } => {
                if v.truthy() == want {
                    next = target;
                }
            }
            FinishKind::Concat {
                a,
                b,
                slot,
                total,
                last,
            } => {
                self.set(slot, v);
                match self.concat_step(total, last)? {
                    ConcatStep::Done => {
                        self.set(reg(a), self.get(reg(b)));
                        self.safepoint();
                    }
                    ConcatStep::Call {
                        call,
                        slot,
                        total,
                        last,
                    } => {
                        let kind = FinishKind::Concat {
                            a,
                            b,
                            slot,
                            total,
                            last,
                        };
                        self.push_meta(call, kind, finish.pc)?;
                        return Ok(Flow::Continue);
                    }
                }
            }
            FinishKind::NameCall { a, key } => {
                self.set(reg(a), v);
                if v.is_nil() {
                    let key = proto
                        .and_then(|p| p.k.get(key as usize).copied())
                        .unwrap_or_default();
                    let receiver = self.get(reg(a).saturating_add(1));
                    return Err(self.missing_method(receiver, key));
                }
            }
            FinishKind::Import { a, aux, done } => {
                let empty: &[Value] = &[];
                let k = proto.map_or(empty, |p| &p.k[..]);
                match self.import_steps(k, aux, done, v)? {
                    Ok(v) => self.set(reg(a), v),
                    Err((call, done)) => {
                        self.push_meta(call, FinishKind::Import { a, aux, done }, finish.pc)?;
                        return Ok(Flow::Continue);
                    }
                }
            }
            FinishKind::IterPrep { a } => {
                if self.get(reg(a)).is_nil() {
                    return Err(self.type_error(Value::Nil, "call"));
                }
            }
            FinishKind::ForGLoop { a, target } => {
                let first = self.get(reg(a).saturating_add(3));
                self.set(reg(a).saturating_add(2), first);
                if !first.is_nil() {
                    next = target;
                }
            }
        }
        if let Some(frame) = self.exec.frames.last_mut() {
            frame.set_savedpc(next);
        }
        Ok(Flow::Continue)
    }

    /// Register `a` of the running Lua frame (the frame on top), for a
    /// general tail outside the dispatch loop's locals.
    #[inline]
    fn set_top_reg(&mut self, a: u8, v: Value) {
        let base = self.exec.frames.last().map_or(0, Frame::base);
        self.set(base.saturating_add(usize::from(a)), v);
    }

    /// The rest of an instruction storing to register `a` after its
    /// metamethod step: true when it stored (the frame continues in
    /// place), false when it pushed the metamethod's call.
    #[cold]
    #[inline(never)]
    fn store_tail(&mut self, step: Meta, a: u8, pc: usize) -> VmResult<bool> {
        match step {
            Meta::Done(v) => {
                self.set_top_reg(a, v);
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Store(a), pc)?;
                Ok(false)
            }
        }
    }

    /// An arithmetic register arm (`insn`, with constants `k`) whose
    /// operands are not two numbers: vectors, string coercion or the
    /// metamethod (`store_tail`). The operands are read again here from
    /// the instruction, so the arm's fast path keeps them in registers
    /// rather than in memory for this call.
    #[cold]
    #[inline(never)]
    fn arith_tail(&mut self, insn: u32, k: &[Value], pc: usize) -> VmResult<bool> {
        let base = self.exec.frames.last().map_or(0, Frame::base);
        let (a, b, c) = (insn_a(insn), insn_b(insn), insn_c(insn));
        let reg = |vm: &Core, r: u8| vm.get(base.saturating_add(usize::from(r)));
        let kv = |i: u8| k.get(usize::from(i)).copied().unwrap_or_default();
        let (op, x, y) = match insn_op(insn) {
            op::ADD => (Arith::Add, reg(self, b), reg(self, c)),
            op::SUB => (Arith::Sub, reg(self, b), reg(self, c)),
            op::MUL => (Arith::Mul, reg(self, b), reg(self, c)),
            op::DIV => (Arith::Div, reg(self, b), reg(self, c)),
            op::MOD => (Arith::Mod, reg(self, b), reg(self, c)),
            op::POW => (Arith::Pow, reg(self, b), reg(self, c)),
            op::IDIV => (Arith::Idiv, reg(self, b), reg(self, c)),
            op::ADDK => (Arith::Add, reg(self, b), kv(c)),
            op::SUBK => (Arith::Sub, reg(self, b), kv(c)),
            op::MULK => (Arith::Mul, reg(self, b), kv(c)),
            op::DIVK => (Arith::Div, reg(self, b), kv(c)),
            op::MODK => (Arith::Mod, reg(self, b), kv(c)),
            op::POWK => (Arith::Pow, reg(self, b), kv(c)),
            op::IDIVK => (Arith::Idiv, reg(self, b), kv(c)),
            op::SUBRK => (Arith::Sub, kv(b), reg(self, c)),
            op::DIVRK => (Arith::Div, kv(b), reg(self, c)),
            op::MINUS => (Arith::Unm, reg(self, b), reg(self, b)),
            _ => return Err(self.runtime_error("invalid opcode")),
        };
        // Vectors (two, or one and a number) without the general step: no
        // coercion, metamethod or error is possible here.
        if let Some(v) = op.vector(x, y) {
            self.set_top_reg(a, v);
            return Ok(true);
        }
        let step = self.arith_step(op, x, y)?;
        self.store_tail(step, a, pc)
    }

    /// A conditional jump (`insn`, its `aux` word, `pc` past the
    /// instruction word) the register arm could not decide: the pc to go
    /// on from, or `None` when it pushed the metamethod, whose result
    /// branches.
    #[cold]
    #[inline(never)]
    fn compare_tail(&mut self, insn: u32, aux: u32, pc: usize) -> VmResult<Option<usize>> {
        let base = self.exec.frames.last().map_or(0, Frame::base);
        let ra = self.get(base.saturating_add(usize::from(insn_a(insn))));
        let rb = self.get(base.saturating_add(aux as usize));
        let o = insn_op(insn);
        let want = matches!(o, op::JUMPIFEQ | op::JUMPIFLE | op::JUMPIFLT);
        let target = jump(pc, insn_d(insn));
        let next = pc.saturating_add(1);
        let branch = |result: bool| if result == want { target } else { next };
        let step = match o {
            op::JUMPIFEQ | op::JUMPIFNOTEQ => {
                if !ra.same_type(rb) {
                    return Ok(Some(branch(false)));
                }
                self.equal_step(ra, rb)
            }
            op::JUMPIFLE | op::JUMPIFNOTLE => self.less_equal_step(ra, rb)?,
            _ => self.less_than_step(ra, rb)?,
        };
        match step {
            Meta::Done(v) => Ok(Some(branch(v.truthy()))),
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Branch { want, target }, next)?;
                Ok(None)
            }
        }
    }

    /// `FORNPREP` with an operand that is not a number: each is converted
    /// from a string or the loop raises.
    #[cold]
    #[inline(never)]
    fn fornprep_tail(&mut self, a: u8) -> VmResult<()> {
        let base = self.exec.frames.last().map_or(0, Frame::base);
        for (offset, what) in [(0usize, "limit"), (1, "step"), (2, "initial value")] {
            let slot = base.saturating_add(usize::from(a)).saturating_add(offset);
            let v = self.get(slot);
            if matches!(v, Value::Number(_)) {
                continue;
            }
            match self.to_number(v) {
                Some(n) => self.set(slot, Value::Number(n)),
                None => {
                    let tn = self.obj_type_name(v);
                    return Err(self.runtime_error(format!(
                        "invalid 'for' {what} (number expected, got {tn})"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Runs the frame stack until `execute`'s frame returns, the thread
    /// finishes, or the main thread yields to the host.
    pub(crate) fn run_frames(&mut self, host: &mut dyn Dispatch) -> VmResult<Exit> {
        // The prototypes, held for the loop (heap.rs, "Prototypes"). Nothing
        // the loop runs adds one, but a newer table is picked up anyway.
        let mut protos = std::sync::Arc::clone(self.heap.proto_table());
        let tm_index = self.tm(crate::vm::Tm::Index);
        let tm_namecall = self.tm(crate::vm::Tm::NameCall);
        let vec_keys = self.vec_keys;
        'frame: loop {
            let Some(frame) = self.exec.frames.last() else {
                return Ok(Exit::Returned);
            };
            let Some(proto_id) = frame.proto() else {
                match self.step_native(host)? {
                    Flow::Exit(exit) => return Ok(exit),
                    Flow::Inline | Flow::Continue => continue 'frame,
                }
            };
            if !std::sync::Arc::ptr_eq(&protos, self.heap.proto_table()) {
                protos = std::sync::Arc::clone(self.heap.proto_table());
            }
            // The running frame's locals. `CALL` of a Lua function and
            // `RETURN` to a plain Lua caller switch them in place
            // (docs/luau-safe-vm-call-path.md, 4.3) without leaving the
            // dispatch loop; everything else re-enters this loop. The loop
            // carries the window, the code, the inline cache, the constants,
            // `pc`, the closure, its env and `frame_top`.
            let proto = protos.get(proto_id);
            let mut closure = frame.closure;
            let mut env_id = self.closure_env(closure);
            let mut base = frame.base();
            let mut frame_top = frame.top();
            let mut pc = frame.savedpc();
            let mut code: &[u32] = &proto.code;
            let mut ic: &[AtomicU16] = &proto.ic;
            let mut k: &[Value] = &proto.k;
            let mut children: &[ProtoId] = &proto.children;

            // Switches the locals to frame `$frame` running `$proto` with
            // environment `$env` from `$pc`.
            macro_rules! switch_to {
                ($frame:expr, $proto:expr, $env:expr, $pc:expr) => {{
                    let frame: Frame = $frame;
                    let proto = $proto;
                    closure = frame.closure;
                    env_id = $env;
                    base = frame.base();
                    frame_top = frame.top();
                    pc = $pc;
                    code = &proto.code;
                    ic = &proto.ic;
                    k = &proto.k;
                    children = &proto.children;
                }};
            }
            // The running frame (the frame on top) as it is stored.
            macro_rules! top_frame {
                () => {
                    self.exec.frames.last().copied().unwrap_or_default()
                };
            }

            macro_rules! reg {
                ($i:expr) => {
                    self.get(base.saturating_add($i as usize))
                };
            }
            macro_rules! set_reg {
                ($i:expr, $v:expr) => {{
                    let v = $v;
                    self.set(base.saturating_add($i as usize), v);
                }};
            }
            macro_rules! kst {
                ($i:expr) => {
                    k.get($i as usize).copied().unwrap_or_default()
                };
            }
            macro_rules! aux {
                () => {
                    code.get(pc).copied().unwrap_or(0)
                };
            }
            // Slow-path fallback for `FASTCALL*` when `safeenv` and
            // `insn_op(call) == op::CALL` have already been verified.
            macro_rules! fastcall_checked {
                ($id:expr, $call_at:expr, $call:expr, $args:expr) => {{
                    if let Some(fast) = crate::fastcall::entry($id) {
                        let ra = base.saturating_add(usize::from(insn_a($call)));
                        let nresults = i32::from(insn_c($call)).saturating_sub(1);
                        let (args, nparams): ([Value; 3], usize) = $args;
                        if let Some(n) = (fast.f)(self, ra, nresults, args, nparams) {
                            self.exec.top = if nresults < 0 {
                                ra.saturating_add(n)
                            } else {
                                frame_top
                            };
                            pc = $call_at.saturating_add(1);
                            if fast.allocates {
                                self.safepoint();
                            }
                        }
                    }
                }};
            }
            // A metamethod step's value, or push its call and re-dispatch.
            macro_rules! meta {
                ($step:expr, $kind:expr, $next:expr) => {
                    match $step {
                        Meta::Done(v) => v,
                        Meta::Call(call) => {
                            self.push_meta(call, $kind, $next)?;
                            continue 'frame;
                        }
                    }
                };
            }
            // The running frame's register window
            // (docs/luau-safe-vm-register-window.md, 4.1): a borrow of the
            // 256 stack slots from `base`, which every Lua frame has
            // (`Core::ensure_frame`). Taken here, after `switch_to!`, and at
            // the end of every general arm; the compiler rejects a use after
            // a `&mut self` call that did not take it again.
            macro_rules! window {
                () => {
                    match self
                        .exec
                        .stack
                        .get_mut(base..)
                        .and_then(|s| s.first_chunk_mut::<WINDOW>())
                    {
                        Some(w) => w,
                        None => return Err(self.window_error()),
                    }
                };
            }
            let mut regs = window!();
            // Register `$i` (a `u8` operand) of the window: in bounds by
            // type, so no check.
            // (`get` on a `u8` index into 256 slots: the compiler drops the
            // check, and no index expression appears for the lints.)
            macro_rules! r {
                ($i:expr) => {
                    regs.get(usize::from($i)).copied().unwrap_or_default()
                };
            }
            macro_rules! set_r {
                ($i:expr, $v:expr) => {{
                    let v = $v;
                    if let Some(slot) = regs.get_mut(usize::from($i)) {
                        *slot = v;
                    }
                }};
            }
            // `self.exec.pc` is written by general arms only, first thing
            // (4.2): a register arm cannot raise, call, allocate or be
            // observed, so nothing reads it while one runs.
            macro_rules! sync_pc {
                () => {
                    self.exec.pc = pc
                };
            }
            // Arithmetic register arms:
            // - `arith_num!`: numbers only (`MOD`, `POW`, `MODK`).
            // - `arith_vv!`: numbers + vector-vector (`ADD`, `SUB`, `ADDK`, `SUBK`, `SUBRK`).
            // - `arith_vvn!`: numbers + vector-vector + vector-number + number-vector (`MUL`, `DIV`, ...).
            // - `arith_idiv!`: same operands as `arith_vvn!` for `IDIV` / `IDIVK`.
            macro_rules! arith_num {
                ($insn:ident, $a:ident, $op:expr, $x:expr, $y:expr) => {{
                    if let (Value::Number(p), Value::Number(q)) = ($x, $y) {
                        set_r!($a, Value::Number($op.number(p, q)));
                        continue;
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! arith_vv {
                ($insn:ident, $a:ident, $op:tt, $x:expr, $y:expr) => {{
                    match ($x, $y) {
                        (Value::Number(p), Value::Number(q)) => {
                            set_r!($a, Value::Number(p $op q));
                            continue;
                        }
                        (Value::Vector([x0, y0, z0]), Value::Vector([x1, y1, z1])) => {
                            set_r!($a, Value::Vector([x0 $op x1, y0 $op y1, z0 $op z1]));
                            continue;
                        }
                        _ => {}
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! arith_vvn {
                ($insn:ident, $a:ident, $op:tt, $x:expr, $y:expr) => {{
                    match ($x, $y) {
                        (Value::Number(p), Value::Number(q)) => {
                            set_r!($a, Value::Number(p $op q));
                            continue;
                        }
                        (Value::Vector([x0, y0, z0]), Value::Vector([x1, y1, z1])) => {
                            set_r!($a, Value::Vector([x0 $op x1, y0 $op y1, z0 $op z1]));
                            continue;
                        }
                        (Value::Vector([x0, y0, z0]), Value::Number(n)) => {
                            let n = n as f32;
                            set_r!($a, Value::Vector([x0 $op n, y0 $op n, z0 $op n]));
                            continue;
                        }
                        (Value::Number(n), Value::Vector([x0, y0, z0])) => {
                            let n = n as f32;
                            set_r!($a, Value::Vector([n $op x0, n $op y0, n $op z0]));
                            continue;
                        }
                        _ => {}
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! arith_idiv {
                ($insn:ident, $a:ident, $x:expr, $y:expr) => {{
                    match ($x, $y) {
                        (Value::Number(p), Value::Number(q)) => {
                            set_r!($a, Value::Number((p / q).floor()));
                            continue;
                        }
                        (Value::Vector([x0, y0, z0]), Value::Vector([x1, y1, z1])) => {
                            set_r!(
                                $a,
                                Value::Vector([
                                    crate::meta::vidiv(x0, x1),
                                    crate::meta::vidiv(y0, y1),
                                    crate::meta::vidiv(z0, z1),
                                ])
                            );
                            continue;
                        }
                        (Value::Vector([x0, y0, z0]), Value::Number(n)) => {
                            let n = n as f32;
                            set_r!(
                                $a,
                                Value::Vector([
                                    crate::meta::vidiv(x0, n),
                                    crate::meta::vidiv(y0, n),
                                    crate::meta::vidiv(z0, n),
                                ])
                            );
                            continue;
                        }
                        (Value::Number(n), Value::Vector([x0, y0, z0])) => {
                            let n = n as f32;
                            set_r!(
                                $a,
                                Value::Vector([
                                    crate::meta::vidiv(n, x0),
                                    crate::meta::vidiv(n, y0),
                                    crate::meta::vidiv(n, z0),
                                ])
                            );
                            continue;
                        }
                        _ => {}
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            // A conditional jump whose operands are not both numbers (or
            // raw-comparable): the general tail (`Core::compare_tail`).
            macro_rules! compare_tail {
                ($insn:ident, $aux:expr) => {{
                    sync_pc!();
                    match self.compare_tail($insn, $aux, pc)? {
                        Some(next) => {
                            if next < pc && self.interrupt_on {
                                self.interrupt(host)?;
                            }
                            pc = next;
                        }
                        None => continue 'frame,
                    }
                }};
            }
            // Jump target calculation that also triggers the interrupt hook on
            // any backward or self edge (`d < 0`), preventing crafted raw
            // bytecode from looping via `OP_JUMP`/`OP_JUMPIF*` without hitting
            // a safepoint.
            macro_rules! jump_checked {
                ($offset:expr) => {{
                    let d = $offset;
                    if d < 0 && self.interrupt_on {
                        sync_pc!();
                        self.interrupt(host)?;
                        regs = window!();
                    }
                    jump(pc, d)
                }};
            }
            macro_rules! jump_checked_tail {
                ($offset:expr) => {{
                    let d = $offset;
                    if d < 0 && self.interrupt_on {
                        sync_pc!();
                        self.interrupt(host)?;
                    }
                    jump(pc, d)
                }};
            }

            loop {
                let Some(&insn) = code.get(pc) else {
                    self.exec.pc = pc;
                    return Err(self.runtime_error("execution ran past the end of the function"));
                };
                pc = pc.saturating_add(1);
                let a = insn_a(insn);
                let b = insn_b(insn);
                let c = insn_c(insn);
                // Register arms end in `continue`; general arms start with
                // `sync_pc!()` and fall through to take the window again.
                match insn_op(insn) {
                    op::NOP | op::COVERAGE | op::PREPVARARGS | op::CAPTURE => continue,
                    // Under safeenv the builtin's fast body runs here and
                    // the CALL is skipped (`fastcall.rs`); a body that does
                    // not apply falls through to the CALL. C counts from the
                    // instruction after FASTCALL, which for the forms with an
                    // aux word is the aux word itself (upstream: `skip = C -
                    // 1` after `pc++` past aux).
                    op::FASTCALL => {
                        if !self.heap.table(env_id).safeenv {
                            continue;
                        }
                        let call_at = pc.saturating_add(usize::from(c));
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        sync_pc!();
                        let ra = base.saturating_add(usize::from(insn_a(call)));
                        let nparams = match insn_b(call) {
                            0 => self.exec.top.saturating_sub(ra.saturating_add(1)),
                            nb => usize::from(nb).saturating_sub(1),
                        };
                        let arg = |i: usize| self.get(ra.saturating_add(i));
                        let args = ([arg(1), arg(2), arg(3)], nparams);
                        fastcall_checked!(a, call_at, call, args);
                    }
                    // The other forms read their arguments from the window;
                    // pure builtins run inline inside the register window
                    // without dropping `regs` or making an indirect call.
                    op::FASTCALL1 => {
                        if !self.heap.table(env_id).safeenv {
                            continue;
                        }
                        let call_at = pc.saturating_add(usize::from(c));
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a0 = r!(b);
                        let nres_byte = insn_c(call);
                        if a == 1 && nres_byte == 1 && a0.truthy() {
                            self.exec.top = frame_top;
                            pc = call_at.saturating_add(1);
                            continue;
                        }
                        if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline1(a, a0, &self.heap)
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.saturating_add(usize::from(ra)).saturating_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.saturating_add(1);
                            continue;
                        }
                        let args = ([a0, Value::Nil, Value::Nil], 1);
                        sync_pc!();
                        fastcall_checked!(a, call_at, call, args);
                    }
                    op::FASTCALL2 => {
                        let aux = aux!();
                        pc = pc.saturating_add(1);
                        if !self.heap.table(env_id).safeenv {
                            continue;
                        }
                        let call_at = pc.saturating_add(usize::from(c)).saturating_sub(1);
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a0 = r!(b);
                        let a1 = r!(aux as u8);
                        let nres_byte = insn_c(call);
                        if a == 52 && nres_byte <= 1 {
                            if let Value::Table(t) = a0
                                && !self.heap.table(t).readonly
                            {
                                let n = self.heap.table(t).len();
                                if n < self.heap.table(t).array().len() {
                                    let _ = self.heap.table_set_array_slot(t, n, a1);
                                    self.exec.top = if nres_byte == 0 {
                                        base.saturating_add(usize::from(insn_a(call)))
                                    } else {
                                        frame_top
                                    };
                                    pc = call_at.saturating_add(1);
                                    continue;
                                }
                            }
                        } else if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline2(a, a0, a1, &self.heap)
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.saturating_add(usize::from(ra)).saturating_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.saturating_add(1);
                            continue;
                        }
                        let args = ([a0, a1, Value::Nil], 2);
                        sync_pc!();
                        fastcall_checked!(a, call_at, call, args);
                    }
                    op::FASTCALL2K => {
                        let aux = aux!();
                        pc = pc.saturating_add(1);
                        if !self.heap.table(env_id).safeenv {
                            continue;
                        }
                        let call_at = pc.saturating_add(usize::from(c)).saturating_sub(1);
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a0 = r!(b);
                        let a1 = kst!(aux);
                        let nres_byte = insn_c(call);
                        if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline2(a, a0, a1, &self.heap)
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.saturating_add(usize::from(ra)).saturating_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.saturating_add(1);
                            continue;
                        }
                        let args = ([a0, a1, Value::Nil], 2);
                        sync_pc!();
                        fastcall_checked!(a, call_at, call, args);
                    }
                    op::FASTCALL3 => {
                        let aux = aux!();
                        pc = pc.saturating_add(1);
                        if !self.heap.table(env_id).safeenv {
                            continue;
                        }
                        let call_at = pc.saturating_add(usize::from(c)).saturating_sub(1);
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a0 = r!(b);
                        let a1 = r!(aux as u8);
                        let a2 = r!((aux >> 8) as u8);
                        let nres_byte = insn_c(call);
                        if nres_byte <= 1
                            && crate::fastcall::try_inline3_write(a, a0, a1, a2, &mut self.heap)
                        {
                            self.exec.top = if nres_byte == 0 {
                                base.saturating_add(usize::from(insn_a(call)))
                            } else {
                                frame_top
                            };
                            pc = call_at.saturating_add(1);
                            continue;
                        }
                        if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline3(a, a0, a1, a2)
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.saturating_add(usize::from(ra)).saturating_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.saturating_add(1);
                            continue;
                        }
                        let args = ([a0, a1, a2], 3);
                        sync_pc!();
                        fastcall_checked!(a, call_at, call, args);
                    }
                    op::LOADNIL => {
                        set_r!(a, Value::Nil);
                        continue;
                    }
                    op::LOADB => {
                        set_r!(a, Value::Boolean(b != 0));
                        pc = pc.saturating_add(usize::from(c));
                        continue;
                    }
                    op::LOADN => {
                        set_r!(a, Value::Number(f64::from(insn_d(insn))));
                        continue;
                    }
                    op::LOADK => {
                        set_r!(a, kst!(insn_d(insn)));
                        continue;
                    }
                    op::LOADKX => {
                        let aux = aux!();
                        pc = pc.saturating_add(1);
                        set_r!(a, kst!(aux));
                        continue;
                    }
                    op::MOVE => {
                        set_r!(a, r!(b));
                        continue;
                    }
                    op::GETGLOBAL => {
                        let insn_pc = pc.wrapping_sub(1);
                        let key = kst!(aux!());
                        if self.limits.max_meta_chain > 0
                            && let Value::String(key_id) = key
                        {
                            let v = self
                                .heap
                                .table(env_id)
                                .get_str_cached(key_id, ic.get(insn_pc));
                            if !v.is_nil() {
                                set_r!(a, v);
                                pc = pc.saturating_add(1);
                                continue;
                            }
                        }
                        sync_pc!();
                        pc = pc.saturating_add(1);
                        let v = if self.limits.max_meta_chain > 0 {
                            self.heap.table(env_id).get(key)
                        } else {
                            Value::Nil
                        };
                        let v = if v.is_nil() {
                            meta!(
                                self.get_table_step(Value::Table(env_id), key)?,
                                FinishKind::Store(a),
                                pc
                            )
                        } else {
                            v
                        };
                        set_reg!(a, v);
                    }
                    op::SETGLOBAL => {
                        sync_pc!();
                        let key = kst!(aux!());
                        pc = pc.saturating_add(1);
                        let env = self.closure_env(closure);
                        meta!(
                            self.set_table_step(Value::Table(env), key, reg!(a))?,
                            FinishKind::Discard,
                            pc
                        );
                    }
                    // Upvalues (4.5): a value capture and a closed
                    // reference are read and written beside the window, by
                    // heap field; an open reference names an absolute stack
                    // slot, so it is general.
                    op::GETUPVAL => {
                        let raw = match self.heap.function(closure) {
                            Function::Lua(c) => {
                                c.upvals.get(usize::from(b)).copied().unwrap_or_default()
                            }
                            Function::Native(_) => Value::Nil,
                        };
                        let v = match raw {
                            Value::UpRef(id) => match self.heap.upval(id) {
                                Upval::Closed(v) => v,
                                Upval::Open(..) => {
                                    sync_pc!();
                                    let v = self.upval_get(id);
                                    regs = window!();
                                    set_r!(a, v);
                                    continue;
                                }
                            },
                            v => v,
                        };
                        set_r!(a, v);
                        continue;
                    }
                    op::SETUPVAL => {
                        let v = r!(a);
                        let raw = match self.heap.function(closure) {
                            Function::Lua(c) => {
                                c.upvals.get(usize::from(b)).copied().unwrap_or_default()
                            }
                            Function::Native(_) => Value::Nil,
                        };
                        match raw {
                            Value::UpRef(id) => match self.heap.upval(id) {
                                Upval::Closed(_) => self.heap.set_upval(id, Upval::Closed(v)),
                                Upval::Open(..) => {
                                    sync_pc!();
                                    self.upval_set(id, v);
                                    regs = window!();
                                }
                            },
                            _ => {
                                if let Function::Lua(c) =
                                    self.heap.function_mut_if(closure, v.is_collectable())
                                    && let Some(slot) = c.upvals.get_mut(usize::from(b))
                                {
                                    *slot = v;
                                }
                            }
                        }
                        continue;
                    }
                    op::CLOSEUPVALS => {
                        sync_pc!();
                        self.close_upvals(base.saturating_add(usize::from(a)));
                    }
                    op::GETIMPORT => {
                        let insn_pc = pc.wrapping_sub(1);
                        let kv = kst!(insn_d(insn));
                        let env_tbl = self.heap.table(env_id);
                        if !kv.is_nil() && env_tbl.safeenv {
                            set_r!(a, kv);
                            pc = pc.saturating_add(1);
                            continue;
                        }
                        let aux = aux!();
                        if self.limits.max_meta_chain > 0 {
                            let count = aux >> 30;
                            if count == 1
                                && let Value::String(k0) = kst!(import_key(aux, 0))
                            {
                                let v = env_tbl.get_str_cached(k0, ic.get(insn_pc));
                                if !v.is_nil() {
                                    set_r!(a, v);
                                    pc = pc.saturating_add(1);
                                    continue;
                                }
                            } else if count == 2
                                && let Value::String(k0) = kst!(import_key(aux, 0))
                                && let Value::Table(t1) =
                                    env_tbl.get_str_cached(k0, ic.get(insn_pc))
                                && let Value::String(k1) = kst!(import_key(aux, 1))
                            {
                                let v = self.heap.table(t1).get_str_cached(k1, ic.get(pc));
                                if !v.is_nil() {
                                    set_r!(a, v);
                                    pc = pc.saturating_add(1);
                                    continue;
                                }
                            }
                        }
                        sync_pc!();
                        pc = pc.saturating_add(1);
                        // C++ `luaV_getimport` with `propagatenil` false.
                        match self.import_steps(k, aux, 0, Value::Table(env_id))? {
                            Ok(v) => set_reg!(a, v),
                            Err((call, done)) => {
                                self.push_meta(call, FinishKind::Import { a, aux, done }, pc)?;
                                continue 'frame;
                            }
                        }
                    }
                    // Tables beside the window (4.4): a raw read that finds a
                    // value (or nil on a table without a metatable), or an
                    // in-place store, directly in the register window.
                    op::GETTABLE => {
                        if self.limits.max_meta_chain > 0
                            && let Value::Table(t) = r!(b)
                        {
                            let table = self.heap.table(t);
                            let key = r!(c);
                            if let Value::Number(n) = key {
                                let i = n as i32;
                                if f64::from(i) == n
                                    && i >= 1
                                    && let Some(&v) = table.array().get(i.wrapping_sub(1) as usize)
                                    && (!v.is_nil() || table.meta.is_none())
                                {
                                    set_r!(a, v);
                                    continue;
                                }
                            }
                            let v = table.get(key);
                            if !v.is_nil() || table.meta.is_none() {
                                set_r!(a, v);
                                continue;
                            }
                        }
                        sync_pc!();
                        let v = meta!(
                            self.get_table_step(reg!(b), reg!(c))?,
                            FinishKind::Store(a),
                            pc
                        );
                        set_reg!(a, v);
                    }
                    op::SETTABLE => {
                        if self.limits.max_meta_chain > 0
                            && let Value::Table(t) = r!(b)
                        {
                            let v = r!(a);
                            let key = r!(c);
                            if let Value::Number(n) = key {
                                let i = n as i32;
                                if f64::from(i) == n
                                    && i >= 1
                                    && self.heap.table_set_live_array_slot(
                                        t,
                                        i.wrapping_sub(1) as usize,
                                        v,
                                    )
                                {
                                    continue;
                                }
                            } else if self.heap.table_set_live_slot(t, key, v) {
                                continue;
                            }
                        }
                        sync_pc!();
                        let epoch_before = self.heap.alloc_epoch();
                        meta!(
                            self.set_table_step(reg!(b), reg!(c), reg!(a))?,
                            FinishKind::Discard,
                            pc
                        );
                        if self.heap.alloc_epoch() != epoch_before {
                            self.safepoint();
                        }
                    }
                    op::GETTABLEKS => {
                        let insn_pc = pc.wrapping_sub(1);
                        let key = kst!(aux!());
                        let rb = r!(b);
                        let mut missed = None;
                        if let Value::String(key_id) = key {
                            match rb {
                                Value::Table(t) if self.limits.max_meta_chain > 0 => {
                                    let table = self.heap.table(t);
                                    let v = table.get_str_cached(key_id, ic.get(insn_pc));
                                    if !v.is_nil() {
                                        set_r!(a, v);
                                        pc = pc.saturating_add(1);
                                        continue;
                                    }
                                    match table.meta {
                                        None => {
                                            set_r!(a, Value::Nil);
                                            pc = pc.saturating_add(1);
                                            continue;
                                        }
                                        Some(mut cur_mt) => {
                                            let mut resolved = None;
                                            for _ in 1..self.limits.max_meta_chain.min(4) {
                                                let idx =
                                                    self.heap.table(cur_mt).get_str_hint(tm_index);
                                                match idx {
                                                    Value::Nil => {
                                                        resolved = Some(Value::Nil);
                                                        break;
                                                    }
                                                    Value::Table(idx_t) => {
                                                        let next_tbl = self.heap.table(idx_t);
                                                        let mv = next_tbl
                                                            .get_str_cached(key_id, ic.get(pc));
                                                        if !mv.is_nil() {
                                                            resolved = Some(mv);
                                                            break;
                                                        }
                                                        let Some(next_mt) = next_tbl.meta else {
                                                            resolved = Some(Value::Nil);
                                                            break;
                                                        };
                                                        cur_mt = next_mt;
                                                    }
                                                    _ => break,
                                                }
                                            }
                                            if let Some(mv) = resolved {
                                                set_r!(a, mv);
                                                pc = pc.saturating_add(1);
                                                continue;
                                            }
                                            missed = Some(t);
                                        }
                                    }
                                }
                                Value::Vector(vec) => {
                                    // C++ GETTABLEKS reads x/y/z (either case)
                                    // before any metatable.
                                    if let Some(x) = vector_component_id(vec_keys, vec, key_id) {
                                        set_r!(a, Value::Number(x));
                                        pc = pc.saturating_add(1);
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                        }
                        sync_pc!();
                        pc = pc.saturating_add(1);
                        let object = reg!(b);
                        // Lane 6: a userdata tag's direct-field getter
                        // (`LuauDirectFieldGet`), before `__index`.
                        if let Value::Userdata(ud) = object
                            && let Some(v) = self.direct_field(host, ud, key)
                        {
                            set_reg!(a, v);
                        } else if let Value::Vector(v) = object
                            && let Some(x) = self.vector_component(v, key)
                        {
                            set_reg!(a, Value::Number(x));
                        } else {
                            let step = match missed {
                                Some(t) => self.get_table_miss_step(t, key)?,
                                None => self.get_table_step(object, key)?,
                            };
                            let v = meta!(step, FinishKind::Store(a), pc);
                            set_reg!(a, v);
                        }
                    }
                    op::SETTABLEKS => {
                        let insn_pc = pc.wrapping_sub(1);
                        if self.limits.max_meta_chain > 0
                            && let Value::Table(t) = r!(b)
                            && let Value::String(key) = kst!(aux!())
                        {
                            let v = r!(a);
                            if self
                                .heap
                                .table_set_live_str_slot_cached(t, key, v, ic.get(insn_pc))
                            {
                                pc = pc.saturating_add(1);
                                continue;
                            }
                        }
                        sync_pc!();
                        let key = kst!(aux!());
                        pc = pc.saturating_add(1);
                        let epoch_before = self.heap.alloc_epoch();
                        meta!(
                            self.set_table_step(reg!(b), key, reg!(a))?,
                            FinishKind::Discard,
                            pc
                        );
                        if self.heap.alloc_epoch() != epoch_before {
                            self.safepoint();
                        }
                    }
                    op::GETTABLEN => {
                        if self.limits.max_meta_chain > 0
                            && let Value::Table(t) = r!(b)
                        {
                            let table = self.heap.table(t);
                            let idx = usize::from(c);
                            if let Some(&v) = table.array().get(idx) {
                                if !v.is_nil() || table.meta.is_none() {
                                    set_r!(a, v);
                                    continue;
                                }
                            } else {
                                let v = table.get_int(i64::from(c).saturating_add(1));
                                if !v.is_nil() || table.meta.is_none() {
                                    set_r!(a, v);
                                    continue;
                                }
                            }
                        }
                        sync_pc!();
                        let key = Value::Number(f64::from(c) + 1.0);
                        let v = meta!(self.get_table_step(reg!(b), key)?, FinishKind::Store(a), pc);
                        set_reg!(a, v);
                    }
                    op::SETTABLEN => {
                        if self.limits.max_meta_chain > 0
                            && let Value::Table(t) = r!(b)
                        {
                            let v = r!(a);
                            if self.heap.table_set_live_array_slot(t, usize::from(c), v) {
                                continue;
                            }
                        }
                        sync_pc!();
                        let key = Value::Number(f64::from(c) + 1.0);
                        let epoch_before = self.heap.alloc_epoch();
                        meta!(
                            self.set_table_step(reg!(b), key, reg!(a))?,
                            FinishKind::Discard,
                            pc
                        );
                        if self.heap.alloc_epoch() != epoch_before {
                            self.safepoint();
                        }
                    }
                    op::NEWCLOSURE => {
                        sync_pc!();
                        let Some(&child_id) = usize::try_from(insn_d(insn))
                            .ok()
                            .and_then(|i| children.get(i))
                        else {
                            return Err(self.runtime_error("invalid child prototype"));
                        };
                        let nups = usize::from(protos.get(child_id).nups);
                        let closure_value = LuaClosure {
                            proto_id: child_id,
                            env: env_id,
                            upvals: Upvals::nil(nups),
                        };
                        let f = self.heap.new_function(Function::Lua(closure_value))?;
                        // As upstream: the closure is in its register before the
                        // captures run, so a local function that captures itself
                        // by value sees itself and stays rooted across `find_upval`.
                        set_reg!(a, Value::Function(f));
                        if nups > 0 {
                            if nups <= 8 {
                                let mut captured = [Value::Nil; 8];
                                for ui in 0..nups {
                                    let capture = aux!();
                                    pc = pc.saturating_add(1);
                                    let ub = insn_b(capture);
                                    let uv = match insn_a(capture) {
                                        CAPTURE_VAL => reg!(ub),
                                        CAPTURE_REF => Value::UpRef(
                                            self.find_upval(base.saturating_add(usize::from(ub)))?,
                                        ),
                                        _ => self.closure_upval_raw(closure, usize::from(ub)),
                                    };
                                    if let Some(slot) = captured.get_mut(ui) {
                                        *slot = uv;
                                    }
                                }
                                if let Function::Lua(c) = self.heap.function_mut_unbarriered(f)
                                    && let (Some(dst), Some(src)) = (
                                        c.upvals.as_mut_slice().get_mut(..nups),
                                        captured.get(..nups),
                                    )
                                {
                                    dst.copy_from_slice(src);
                                }
                            } else {
                                for ui in 0..nups {
                                    let capture = aux!();
                                    pc = pc.saturating_add(1);
                                    let ub = insn_b(capture);
                                    let uv = match insn_a(capture) {
                                        CAPTURE_VAL => reg!(ub),
                                        CAPTURE_REF => Value::UpRef(
                                            self.find_upval(base.saturating_add(usize::from(ub)))?,
                                        ),
                                        _ => self.closure_upval_raw(closure, usize::from(ub)),
                                    };
                                    if let Function::Lua(c) = self.heap.function_mut_unbarriered(f)
                                        && let Some(slot) = c.upvals.get_mut(ui)
                                    {
                                        *slot = uv;
                                    }
                                }
                            }
                        }
                        self.safepoint();
                    }
                    op::DUPCLOSURE => {
                        let kv = kst!(insn_d(insn));
                        if let Value::Function(kid) = kv
                            && let Function::Lua(kc) = self.heap.function(kid)
                            && kc.env == env_id
                            && kc.upvals.is_empty()
                        {
                            set_r!(a, Value::Function(kid));
                            continue;
                        }
                        sync_pc!();
                        let Value::Function(kid) = kv else {
                            return Err(self.runtime_error("invalid closure constant"));
                        };
                        let (kproto_id, kenv, nups, kpreload) = match self.heap.function(kid) {
                            Function::Lua(kc) => {
                                (kc.proto_id, kc.env, kc.upvals.len(), kc.upvals.is_preload())
                            }
                            Function::Native(_) => {
                                return Err(self.runtime_error("invalid closure constant"));
                            }
                        };
                        let fresh = |vm: &mut Core| {
                            let c = LuaClosure {
                                proto_id: kproto_id,
                                env: env_id,
                                upvals: Upvals::nil(nups),
                            };
                            vm.heap.new_function(Function::Lua(c))
                        };
                        let mut ncl = if kenv == env_id { kid } else { fresh(self)? };
                        set_reg!(a, Value::Function(ncl));
                        if ncl == kid
                            && kpreload
                            && let Function::Lua(c) = self.heap.function_mut_if(ncl, false)
                        {
                            c.upvals.materialize_preload();
                        }
                        let mut ui = 0usize;
                        while ui < nups {
                            let capture = code.get(pc.saturating_add(ui)).copied().unwrap_or(0);
                            let ub = insn_b(capture);
                            let uv = if insn_a(capture) == CAPTURE_VAL {
                                reg!(ub)
                            } else {
                                self.closure_upval_raw(closure, usize::from(ub))
                            };
                            if ncl == kid {
                                if self.closure_upval_raw(ncl, ui).raw_eq(uv) {
                                    ui = ui.saturating_add(1);
                                    continue;
                                }
                                if !kpreload {
                                    ncl = fresh(self)?;
                                    set_reg!(a, Value::Function(ncl));
                                    ui = 0;
                                    continue;
                                }
                            }
                            if let Some(slot) = self.closure_upval_slot(ncl, ui) {
                                *slot = uv;
                            }
                            ui = ui.saturating_add(1);
                        }
                        pc = pc.saturating_add(nups);
                        if ncl != kid {
                            self.safepoint();
                        }
                    }
                    op::NAMECALL => {
                        let insn_pc = pc.wrapping_sub(1);
                        let kidx = aux!();
                        let key = kst!(kidx);
                        let rb = r!(b);
                        if let Value::String(key_id) = key {
                            match rb {
                                Value::Table(t) if self.limits.max_meta_chain > 0 => {
                                    let table = self.heap.table(t);
                                    let mut v = table.get_str_cached(key_id, ic.get(insn_pc));
                                    if v.is_nil()
                                        && let Some(mut cur_mt) = table.meta
                                    {
                                        for _ in 1..self.limits.max_meta_chain.min(4) {
                                            let Value::Table(idx_t) =
                                                self.heap.table(cur_mt).get_str_hint(tm_index)
                                            else {
                                                break;
                                            };
                                            let next_tbl = self.heap.table(idx_t);
                                            v = next_tbl.get_str_cached(key_id, ic.get(pc));
                                            if !v.is_nil() {
                                                break;
                                            }
                                            let Some(next_mt) = next_tbl.meta else {
                                                break;
                                            };
                                            cur_mt = next_mt;
                                        }
                                    }
                                    if !v.is_nil() {
                                        set_r!(a.wrapping_add(1), rb);
                                        set_r!(a, v);
                                        pc = pc.saturating_add(1);
                                        continue;
                                    }
                                }
                                Value::String(_) if self.limits.max_meta_chain > 1 => {
                                    if let Some(mt) = self.string_meta {
                                        let mt_tbl = self.heap.table(mt);
                                        if mt_tbl
                                            .get_tm_cached(tm_namecall, TM_FLAG_NAMECALL)
                                            .is_nil()
                                            && let Value::Table(str_lib) =
                                                mt_tbl.get_str_hint(tm_index)
                                        {
                                            let v = self
                                                .heap
                                                .table(str_lib)
                                                .get_str_cached(key_id, ic.get(pc));
                                            if !v.is_nil() {
                                                set_r!(a.wrapping_add(1), rb);
                                                set_r!(a, v);
                                                pc = pc.saturating_add(1);
                                                continue;
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        sync_pc!();
                        pc = pc.saturating_add(1);
                        let rb = reg!(b);
                        if self.limits.max_meta_chain > 0
                            && let Value::Table(t) = rb
                        {
                            let v = self.heap.table(t).get(key);
                            set_reg!(usize::from(a).saturating_add(1), rb);
                            let v = if v.is_nil() {
                                meta!(
                                    self.get_table_miss_step(t, key)?,
                                    FinishKind::NameCall { a, key: kidx },
                                    pc
                                )
                            } else {
                                v
                            };
                            set_reg!(a, v);
                            if v.is_nil() {
                                return Err(self.missing_method(rb, key));
                            }
                        } else if let Some(f) =
                            self.fast_tm(self.metatable(rb), crate::vm::Tm::NameCall)
                        {
                            set_reg!(usize::from(a).saturating_add(1), rb);
                            set_reg!(a, f);
                            if let Value::String(name) = key {
                                self.namecall = Some(name);
                            }
                        } else {
                            set_reg!(usize::from(a).saturating_add(1), rb);
                            let v = meta!(
                                self.get_table_step(rb, key)?,
                                FinishKind::NameCall { a, key: kidx },
                                pc
                            );
                            set_reg!(a, v);
                            // Upstream raises this when the CALL after a
                            // NAMECALL finds nil, for any receiver.
                            if v.is_nil() {
                                return Err(self.missing_method(rb, key));
                            }
                        }
                    }
                    op::CALL => {
                        let callee_value = r!(a);
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                        }
                        let callee = base.saturating_add(usize::from(a));
                        let nresults = i32::from(c).saturating_sub(1);
                        let nargs = if b == 0 {
                            self.exec.top.saturating_sub(callee.saturating_add(1))
                        } else {
                            usize::from(b).saturating_sub(1)
                        };
                        if let Value::Function(id) = callee_value {
                            match self.heap.function(id) {
                                Function::Lua(lua) => {
                                    let proto_id = lua.proto_id;
                                    let callee_env = lua.env;
                                    let callee_proto = protos.get(proto_id);
                                    let frame = if !callee_proto.is_vararg {
                                        self.enter_lua_fixed(
                                            callee,
                                            (id, proto_id),
                                            callee_proto,
                                            nargs,
                                            nresults,
                                            pc,
                                        )?
                                    } else {
                                        sync_pc!();
                                        self.exec.top =
                                            callee.saturating_add(1).saturating_add(nargs);
                                        self.enter_lua(callee, id, nargs, nresults)?;
                                        self.exec.frames.last().copied().unwrap_or_default()
                                    };
                                    switch_to!(frame, callee_proto, callee_env, 0);
                                    regs = window!();
                                    continue;
                                }
                                Function::Native(native) => match native.func {
                                    func @ (NativeFn::Plain(_)
                                    | NativeFn::Interruptible(_)
                                    | NativeFn::HostPlain(..)) => {
                                        sync_pc!();
                                        if self.call_frameless(
                                            host,
                                            callee,
                                            (id, func),
                                            nargs,
                                            nresults,
                                            frame_top,
                                        )? || !std::sync::Arc::ptr_eq(
                                            &protos,
                                            self.heap.proto_table(),
                                        ) {
                                            continue 'frame;
                                        }
                                        // `setfenv` may have changed the running closure's env.
                                        env_id = self.closure_env(closure);
                                        regs = window!();
                                        continue;
                                    }
                                    NativeFn::Format(_) => {
                                        let need = callee
                                            .saturating_add(1)
                                            .saturating_add(nargs)
                                            .saturating_add(MIN_STACK);
                                        if self.exec.frames.len().saturating_add(1)
                                            < self.limits.max_calls
                                            && need <= self.exec.stack.len()
                                            && need <= self.limits.max_stack_slots
                                            && let Some(str_id) = crate::libs::string::format_fast(
                                                self, callee, nargs,
                                            )
                                        {
                                            if let Ok(want) = usize::try_from(nresults) {
                                                if want >= 1 {
                                                    self.set(callee, Value::String(str_id));
                                                    if want > 1 {
                                                        self.fill_nil(
                                                            callee.saturating_add(1),
                                                            callee.saturating_add(want),
                                                        );
                                                    }
                                                }
                                                self.exec.top = frame_top;
                                            } else {
                                                self.set(callee, Value::String(str_id));
                                                self.exec.top = callee.saturating_add(1);
                                            }
                                            self.safepoint();
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::Sort(_) => {
                                        let need = callee
                                            .saturating_add(1)
                                            .saturating_add(nargs)
                                            .saturating_add(MIN_STACK);
                                        if self.exec.frames.len().saturating_add(1)
                                            < self.limits.max_calls
                                            && need <= self.exec.stack.len()
                                            && need <= self.limits.max_stack_slots
                                            && crate::libs::sort::sort_fast(self, callee, nargs)
                                                .is_some()
                                        {
                                            if let Ok(want) = usize::try_from(nresults) {
                                                if want > 0 {
                                                    self.fill_nil(
                                                        callee,
                                                        callee.saturating_add(want),
                                                    );
                                                }
                                                self.exec.top = frame_top;
                                            } else {
                                                self.exec.top = callee;
                                            }
                                            self.safepoint();
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::Pcall(_) => {
                                        if nargs >= 1
                                            && let Value::Function(f) =
                                                self.get(callee.saturating_add(1))
                                            && let Function::Lua(lua) = self.heap.function(f)
                                        {
                                            let proto_id = lua.proto_id;
                                            let callee_env = lua.env;
                                            let callee_proto = protos.get(proto_id);
                                            let frame = self.enter_pcall(
                                                (callee, id, nargs, nresults),
                                                (f, proto_id),
                                                callee_proto,
                                                pc,
                                            )?;
                                            switch_to!(frame, callee_proto, callee_env, 0);
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::CoResume(_) => {
                                        if let Some((frame, next_pc)) = self.enter_co_resume(
                                            (callee, id, nargs, nresults),
                                            pc,
                                            false,
                                        ) {
                                            let co_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                co_env,
                                                next_pc
                                            );
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::CoWrap(_) => {
                                        if let Some((frame, next_pc)) = self.enter_co_resume(
                                            (callee, id, nargs, nresults),
                                            pc,
                                            true,
                                        ) {
                                            let co_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                co_env,
                                                next_pc
                                            );
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::CoYield(_) => {
                                        if let Some((frame, next_pc)) =
                                            self.enter_co_yield((callee, id, nargs, nresults), pc)
                                        {
                                            let resumer_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                resumer_env,
                                                next_pc
                                            );
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::Resumable(_) | NativeFn::HostFull(..) => {}
                                },
                            }
                        }
                        sync_pc!();
                        self.exec.top = callee.saturating_add(1).saturating_add(nargs);
                        self.push_call(callee, nargs, nresults, CallMode::Plain)?;
                        if self.exec.frames.last().is_some_and(|f| f.has(Frame::LUA)) {
                            continue 'frame;
                        }
                        match self.step_native(host)? {
                            Flow::Inline => {
                                if !std::sync::Arc::ptr_eq(&protos, self.heap.proto_table()) {
                                    continue 'frame;
                                }
                                env_id = self.closure_env(closure);
                            }
                            Flow::Continue => continue 'frame,
                            Flow::Exit(exit) => return Ok(exit),
                        }
                    }
                    op::CALLFB => {
                        let callee_value = r!(a);
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                        }
                        pc = pc.saturating_add(1);
                        let callee = base.saturating_add(usize::from(a));
                        let nresults = i32::from(c).saturating_sub(1);
                        let nargs = if b == 0 {
                            self.exec.top.saturating_sub(callee.saturating_add(1))
                        } else {
                            usize::from(b).saturating_sub(1)
                        };
                        if let Value::Function(id) = callee_value {
                            match self.heap.function(id) {
                                Function::Lua(lua) => {
                                    let proto_id = lua.proto_id;
                                    let callee_env = lua.env;
                                    let callee_proto = protos.get(proto_id);
                                    let frame = if !callee_proto.is_vararg {
                                        self.enter_lua_fixed(
                                            callee,
                                            (id, proto_id),
                                            callee_proto,
                                            nargs,
                                            nresults,
                                            pc,
                                        )?
                                    } else {
                                        sync_pc!();
                                        self.exec.top =
                                            callee.saturating_add(1).saturating_add(nargs);
                                        self.enter_lua(callee, id, nargs, nresults)?;
                                        self.exec.frames.last().copied().unwrap_or_default()
                                    };
                                    switch_to!(frame, callee_proto, callee_env, 0);
                                    regs = window!();
                                    continue;
                                }
                                Function::Native(native) => match native.func {
                                    func @ (NativeFn::Plain(_)
                                    | NativeFn::Interruptible(_)
                                    | NativeFn::HostPlain(..)) => {
                                        sync_pc!();
                                        if self.call_frameless(
                                            host,
                                            callee,
                                            (id, func),
                                            nargs,
                                            nresults,
                                            frame_top,
                                        )? || !std::sync::Arc::ptr_eq(
                                            &protos,
                                            self.heap.proto_table(),
                                        ) {
                                            continue 'frame;
                                        }
                                        env_id = self.closure_env(closure);
                                        regs = window!();
                                        continue;
                                    }
                                    NativeFn::Format(_) => {
                                        let need = callee
                                            .saturating_add(1)
                                            .saturating_add(nargs)
                                            .saturating_add(MIN_STACK);
                                        if self.exec.frames.len().saturating_add(1)
                                            < self.limits.max_calls
                                            && need <= self.exec.stack.len()
                                            && need <= self.limits.max_stack_slots
                                            && let Some(str_id) = crate::libs::string::format_fast(
                                                self, callee, nargs,
                                            )
                                        {
                                            if let Ok(want) = usize::try_from(nresults) {
                                                if want >= 1 {
                                                    self.set(callee, Value::String(str_id));
                                                    if want > 1 {
                                                        self.fill_nil(
                                                            callee.saturating_add(1),
                                                            callee.saturating_add(want),
                                                        );
                                                    }
                                                }
                                                self.exec.top = frame_top;
                                            } else {
                                                self.set(callee, Value::String(str_id));
                                                self.exec.top = callee.saturating_add(1);
                                            }
                                            self.safepoint();
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::Sort(_) => {
                                        let need = callee
                                            .saturating_add(1)
                                            .saturating_add(nargs)
                                            .saturating_add(MIN_STACK);
                                        if self.exec.frames.len().saturating_add(1)
                                            < self.limits.max_calls
                                            && need <= self.exec.stack.len()
                                            && need <= self.limits.max_stack_slots
                                            && crate::libs::sort::sort_fast(self, callee, nargs)
                                                .is_some()
                                        {
                                            if let Ok(want) = usize::try_from(nresults) {
                                                if want > 0 {
                                                    self.fill_nil(
                                                        callee,
                                                        callee.saturating_add(want),
                                                    );
                                                }
                                                self.exec.top = frame_top;
                                            } else {
                                                self.exec.top = callee;
                                            }
                                            self.safepoint();
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::Pcall(_) => {
                                        if nargs >= 1
                                            && let Value::Function(f) =
                                                self.get(callee.saturating_add(1))
                                            && let Function::Lua(lua) = self.heap.function(f)
                                        {
                                            let proto_id = lua.proto_id;
                                            let callee_env = lua.env;
                                            let callee_proto = protos.get(proto_id);
                                            let frame = self.enter_pcall(
                                                (callee, id, nargs, nresults),
                                                (f, proto_id),
                                                callee_proto,
                                                pc,
                                            )?;
                                            switch_to!(frame, callee_proto, callee_env, 0);
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::CoResume(_) => {
                                        if let Some((frame, next_pc)) = self.enter_co_resume(
                                            (callee, id, nargs, nresults),
                                            pc,
                                            false,
                                        ) {
                                            let co_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                co_env,
                                                next_pc
                                            );
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::CoWrap(_) => {
                                        if let Some((frame, next_pc)) = self.enter_co_resume(
                                            (callee, id, nargs, nresults),
                                            pc,
                                            true,
                                        ) {
                                            let co_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                co_env,
                                                next_pc
                                            );
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::CoYield(_) => {
                                        if let Some((frame, next_pc)) =
                                            self.enter_co_yield((callee, id, nargs, nresults), pc)
                                        {
                                            let resumer_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                resumer_env,
                                                next_pc
                                            );
                                            regs = window!();
                                            continue;
                                        }
                                    }
                                    NativeFn::Resumable(_) | NativeFn::HostFull(..) => {}
                                },
                            }
                        }
                        sync_pc!();
                        self.exec.top = callee.saturating_add(1).saturating_add(nargs);
                        self.push_call(callee, nargs, nresults, CallMode::Plain)?;
                        if self.exec.frames.last().is_some_and(|f| f.has(Frame::LUA)) {
                            continue 'frame;
                        }
                        match self.step_native(host)? {
                            Flow::Inline => {
                                if !std::sync::Arc::ptr_eq(&protos, self.heap.proto_table()) {
                                    continue 'frame;
                                }
                                env_id = self.closure_env(closure);
                            }
                            Flow::Continue => continue 'frame,
                            Flow::Exit(exit) => return Ok(exit),
                        }
                    }
                    op::RETURN => {
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                            regs = window!();
                        }
                        let ra = base.saturating_add(usize::from(a));
                        let n = if b == 0 {
                            self.exec.top.saturating_sub(ra)
                        } else {
                            usize::from(b).saturating_sub(1)
                        };
                        let rv0 = if n >= 1 { r!(a) } else { Value::Nil };
                        // C++ relies on the compiler's CLOSEUPVALS here;
                        // closing again is a no-op for compiled code and
                        // keeps hand-written bytecode from leaving open
                        // upvalues on a dead frame.
                        self.close_upvals(base);
                        // Back to a plain Lua caller: results move down by
                        // register moves and the caller's locals reload here.
                        if let Some((done, caller)) = self.exec.frames.pop_plain() {
                            let nresults = done.nresults();
                            if nresults == 1 {
                                if let Some(slot) = self.exec.stack.get_mut(done.func()) {
                                    *slot = rv0;
                                }
                                self.exec.top = caller.top();
                            } else if nresults == 0 {
                                self.exec.top = caller.top();
                            } else {
                                self.return_plain(done, caller, ra, n);
                            }
                            let caller_env = if caller.closure == closure {
                                env_id
                            } else {
                                self.closure_env(caller.closure)
                            };
                            switch_to!(
                                caller,
                                protos.get(caller.lua_proto()),
                                caller_env,
                                caller.savedpc()
                            );
                            regs = window!();
                            continue;
                        }
                        sync_pc!();
                        let Some((done, pending)) = self.exec.frames.pop() else {
                            return Ok(Exit::Returned);
                        };
                        self.move_results(done.func(), ra, n, done.nresults())?;
                        match self.deliver(done, pending)? {
                            Flow::Exit(exit) => return Ok(exit),
                            Flow::Inline => {
                                if let Some(caller) = self.exec.frames.last().copied()
                                    && caller.has(Frame::LUA)
                                {
                                    let caller_env = self.closure_env(caller.closure);
                                    switch_to!(
                                        caller,
                                        protos.get(caller.lua_proto()),
                                        caller_env,
                                        caller.savedpc()
                                    );
                                    regs = window!();
                                    continue;
                                }
                                continue 'frame;
                            }
                            Flow::Continue => continue 'frame,
                        }
                    }
                    op::JUMP => {
                        pc = jump_checked!(insn_d(insn));
                        continue;
                    }
                    // The interrupt is read by field; only when the host
                    // has one does the arm become general (4.2).
                    op::JUMPBACK => {
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                            regs = window!();
                        }
                        pc = jump(pc, insn_d(insn));
                        continue;
                    }
                    op::JUMPX => {
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                            regs = window!();
                        }
                        pc = jump(pc, insn_e(insn));
                        continue;
                    }
                    op::JUMPIF => {
                        if r!(a).truthy() {
                            pc = jump_checked!(insn_d(insn));
                        }
                        continue;
                    }
                    op::JUMPIFNOT => {
                        if !r!(a).truthy() {
                            pc = jump_checked!(insn_d(insn));
                        }
                        continue;
                    }
                    // Equality of values `equal_step` compares raw (all but
                    // two tables or two userdata, which may have `__eq`).
                    o @ (op::JUMPIFEQ | op::JUMPIFNOTEQ) => {
                        let (ra, rb) = (r!(a), r!(aux!() as u8));
                        let want = o == op::JUMPIFEQ;
                        let result = match (ra, rb) {
                            (Value::Number(x), Value::Number(y)) => Some(x == y),
                            (Value::Table(_), Value::Table(_))
                            | (Value::Userdata(_), Value::Userdata(_)) => None,
                            (Value::Integer(x), Value::Integer(y)) => Some(x == y),
                            _ => Some(ra.same_type(rb) && ra.raw_eq(rb)),
                        };
                        if let Some(result) = result {
                            pc = if result == want {
                                jump_checked!(insn_d(insn))
                            } else {
                                pc.saturating_add(1)
                            };
                            continue;
                        }
                        compare_tail!(insn, aux!());
                    }
                    o @ (op::JUMPIFLE | op::JUMPIFNOTLE) => {
                        let (ra, rb) = (r!(a), r!(aux!() as u8));
                        let want = o == op::JUMPIFLE;
                        if let (Value::Number(x), Value::Number(y)) = (ra, rb) {
                            pc = if (x <= y) == want {
                                jump_checked!(insn_d(insn))
                            } else {
                                pc.saturating_add(1)
                            };
                            continue;
                        }
                        compare_tail!(insn, aux!());
                    }
                    o @ (op::JUMPIFLT | op::JUMPIFNOTLT) => {
                        let (ra, rb) = (r!(a), r!(aux!() as u8));
                        let want = o == op::JUMPIFLT;
                        if let (Value::Number(x), Value::Number(y)) = (ra, rb) {
                            pc = if (x < y) == want {
                                jump_checked!(insn_d(insn))
                            } else {
                                pc.saturating_add(1)
                            };
                            continue;
                        }
                        compare_tail!(insn, aux!());
                    }
                    op::ADD => arith_vv!(insn, a, +, r!(b), r!(c)),
                    op::SUB => arith_vv!(insn, a, -, r!(b), r!(c)),
                    op::MUL => arith_vvn!(insn, a, *, r!(b), r!(c)),
                    op::DIV => arith_vvn!(insn, a, /, r!(b), r!(c)),
                    op::MOD => arith_num!(insn, a, Arith::Mod, r!(b), r!(c)),
                    op::POW => arith_num!(insn, a, Arith::Pow, r!(b), r!(c)),
                    op::IDIV => arith_idiv!(insn, a, r!(b), r!(c)),
                    op::ADDK => arith_vv!(insn, a, +, r!(b), kst!(c)),
                    op::SUBK => arith_vv!(insn, a, -, r!(b), kst!(c)),
                    op::MULK => arith_vvn!(insn, a, *, r!(b), kst!(c)),
                    op::DIVK => arith_vvn!(insn, a, /, r!(b), kst!(c)),
                    op::MODK => arith_num!(insn, a, Arith::Mod, r!(b), kst!(c)),
                    op::IDIVK => arith_idiv!(insn, a, r!(b), kst!(c)),
                    op::POWK => {
                        let (x, y) = (r!(b), kst!(c));
                        if let (Value::Number(nb), Value::Number(nk)) = (x, y) {
                            // C++ specializes ^2, ^0.5 and ^3; sqrt(-0) is
                            // -0 where pow gives 0, so this is observable.
                            let v = if nk == 2.0 {
                                nb * nb
                            } else if nk == 0.5 {
                                nb.sqrt()
                            } else if nk == 3.0 {
                                nb * nb * nb
                            } else {
                                nb.powf(nk)
                            };
                            set_r!(a, Value::Number(v));
                            continue;
                        }
                        sync_pc!();
                        if !self.arith_tail(insn, k, pc)? {
                            continue 'frame;
                        }
                    }
                    op::SUBRK => arith_vv!(insn, a, -, kst!(b), r!(c)),
                    op::DIVRK => arith_vvn!(insn, a, /, kst!(b), r!(c)),
                    op::AND => {
                        let x = r!(b);
                        set_r!(a, if x.truthy() { r!(c) } else { x });
                        continue;
                    }
                    op::OR => {
                        let x = r!(b);
                        set_r!(a, if x.truthy() { x } else { r!(c) });
                        continue;
                    }
                    op::ANDK => {
                        let x = r!(b);
                        set_r!(a, if x.truthy() { kst!(c) } else { x });
                        continue;
                    }
                    op::ORK => {
                        let x = r!(b);
                        set_r!(a, if x.truthy() { x } else { kst!(c) });
                        continue;
                    }
                    op::CONCAT => {
                        sync_pc!();
                        let total = usize::from(c)
                            .saturating_sub(usize::from(b))
                            .saturating_add(1);
                        match self.concat_step(total, base.saturating_add(usize::from(c)))? {
                            ConcatStep::Done => {}
                            ConcatStep::Call {
                                call,
                                slot,
                                total,
                                last,
                            } => {
                                let kind = FinishKind::Concat {
                                    a,
                                    b,
                                    slot,
                                    total,
                                    last,
                                };
                                self.push_meta(call, kind, pc)?;
                                continue 'frame;
                            }
                        }
                        set_reg!(a, reg!(b));
                        self.safepoint();
                    }
                    op::NOT => {
                        set_r!(a, Value::Boolean(!r!(b).truthy()));
                        continue;
                    }
                    op::MINUS => {
                        match r!(b) {
                            Value::Number(n) => {
                                set_r!(a, Value::Number(-n));
                                continue;
                            }
                            Value::Vector([x, y, z]) => {
                                set_r!(a, Value::Vector([-x, -y, -z]));
                                continue;
                            }
                            _ => {}
                        }
                        sync_pc!();
                        if !self.arith_tail(insn, k, pc)? {
                            continue 'frame;
                        }
                    }
                    // A table with no metatable, or a string, beside the
                    // window; anything else (a `__len` question) is general.
                    op::LENGTH => {
                        let x = r!(b);
                        match x {
                            Value::Table(t) if self.heap.table(t).meta.is_none() => {
                                set_r!(a, Value::Number(self.heap.table(t).len() as f64));
                                continue;
                            }
                            Value::String(id) => {
                                set_r!(a, Value::Number(self.heap.str_bytes(id).len() as f64));
                                continue;
                            }
                            _ => {}
                        }
                        sync_pc!();
                        let step = self.length_step(x)?;
                        if !self.store_tail(step, a, pc)? {
                            continue 'frame;
                        }
                    }
                    op::NEWTABLE => {
                        sync_pc!();
                        let narray = aux!() as usize;
                        pc = pc.saturating_add(1);
                        let nhash = if b == 0 {
                            0
                        } else {
                            1usize
                                .checked_shl(u32::from(b).saturating_sub(1))
                                .unwrap_or(usize::MAX)
                        };
                        let t = self.new_table(narray, nhash)?;
                        set_reg!(a, Value::Table(t));
                        self.safepoint();
                    }
                    op::DUPTABLE => {
                        sync_pc!();
                        let Value::Table(template) = kst!(insn_d(insn)) else {
                            return Err(self.runtime_error("invalid table constant"));
                        };
                        // Charged before it is built (`Heap::clone_table`).
                        let t = self.heap.clone_table(template)?;
                        set_reg!(a, Value::Table(t));
                        self.safepoint();
                    }
                    op::SETLIST => {
                        sync_pc!();
                        let index = aux!() as usize;
                        pc = pc.saturating_add(1);
                        let first = base.saturating_add(usize::from(b));
                        let count = if c == 0 {
                            let n = self.exec.top.saturating_sub(first);
                            self.exec.top = frame_top;
                            n
                        } else {
                            usize::from(c).saturating_sub(1)
                        };
                        // C++ skips a non-table (a guard against forged
                        // bytecode); so does this.
                        if let Value::Table(t) = reg!(a)
                            && let Some(start) = index.checked_sub(1)
                        {
                            // Compiled code only fills fresh tables; forged
                            // code must not write a sandboxed one.
                            if self.heap.table(t).readonly {
                                return Err(
                                    self.runtime_error("attempt to modify a readonly table")
                                );
                            }
                            let last = start.saturating_add(count);
                            if last > self.heap.table(t).array().len() {
                                self.resize_array(t, last)?;
                            }
                            let copied = self
                                .exec
                                .stack
                                .get(first..first.saturating_add(count))
                                .is_some_and(|src| self.heap.table_set_array_range(t, start, src));
                            if !copied {
                                for i in 0..count {
                                    let v = self.get(first.saturating_add(i));
                                    let _ = self.heap.table_set_array_slot(
                                        t,
                                        start.saturating_add(i),
                                        v,
                                    );
                                }
                            }
                        }
                    }
                    // Registers `a + 1`, `a + 2` wrap as `u8`: the verifier
                    // keeps them below `maxstacksize`, so they never do.
                    op::FORNPREP => {
                        if !(matches!(r!(a), Value::Number(_))
                            && matches!(r!(a.wrapping_add(1)), Value::Number(_))
                            && matches!(r!(a.wrapping_add(2)), Value::Number(_)))
                        {
                            sync_pc!();
                            self.fornprep_tail(a)?;
                            regs = window!();
                        }
                        let limit = number(r!(a));
                        let step = number(r!(a.wrapping_add(1)));
                        let idx = number(r!(a.wrapping_add(2)));
                        let run = if step > 0.0 {
                            idx <= limit
                        } else {
                            limit <= idx
                        };
                        if !run {
                            pc = jump_checked!(insn_d(insn));
                        }
                        continue;
                    }
                    op::FORNLOOP => {
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                            regs = window!();
                        }
                        let limit = number(r!(a));
                        let step = number(r!(a.wrapping_add(1)));
                        let idx = number(r!(a.wrapping_add(2))) + step;
                        set_r!(a.wrapping_add(2), Value::Number(idx));
                        let run = if step > 0.0 {
                            idx <= limit
                        } else {
                            limit <= idx
                        };
                        if run {
                            pc = jump(pc, insn_d(insn));
                        }
                        continue;
                    }
                    op::FORGPREP => {
                        sync_pc!();
                        let ra = reg!(a);
                        if !matches!(ra, Value::Function(_)) {
                            // C++ reads `__iter` and `__call` from tables and
                            // full userdata only.
                            let mt = match ra {
                                Value::Table(t) => self.heap.table(t).meta,
                                Value::Userdata(u) => self.heap.userdata(u).meta,
                                _ => None,
                            };
                            if let Some(f) = self.fast_tm(mt, crate::vm::Tm::Iter) {
                                let slot = base.saturating_add(usize::from(a));
                                set_reg!(usize::from(a).saturating_add(1), ra);
                                set_reg!(a, f);
                                self.exec.top = slot.saturating_add(2);
                                let finish = Finish {
                                    kind: FinishKind::IterPrep { a },
                                    post: Post::Value,
                                    pc: jump(pc, insn_d(insn)),
                                    saved_top: frame_top,
                                };
                                self.wait_then_call(finish, slot, 1, 3, CallMode::Counted)?;
                                continue 'frame;
                            } else if self.fast_tm(mt, crate::vm::Tm::Call).is_some() {
                                // Called by FORGLOOP.
                            } else if matches!(ra, Value::Table(_)) {
                                set_reg!(usize::from(a).saturating_add(1), ra);
                                set_reg!(
                                    usize::from(a).saturating_add(2),
                                    Value::LightUserdata(0, LU_TAG_ITERATOR)
                                );
                                set_reg!(a, Value::Nil);
                            } else {
                                return Err(self.type_error(ra, "iterate over"));
                            }
                        }
                        pc = jump_checked_tail!(insn_d(insn));
                    }
                    op::FORGLOOP => {
                        if self.interrupt_on {
                            sync_pc!();
                            self.interrupt(host)?;
                            regs = window!();
                        }
                        let aux = aux!();
                        if let (Value::Nil, Value::Table(t)) = (r!(a), r!(a.wrapping_add(1))) {
                            let index = match r!(a.wrapping_add(2)) {
                                Value::LightUserdata(p, _) => {
                                    usize::try_from(p).unwrap_or(usize::MAX)
                                }
                                _ => 0,
                            };
                            let is_inext = (aux as i32) < 0;
                            let nvars = (aux & 0xff) as usize;
                            if !is_inext && nvars > 2 {
                                for i in 2..nvars {
                                    set_r!(a.wrapping_add(3).wrapping_add(i as u8), Value::Nil);
                                }
                            }
                            let table = self.heap.table(t);
                            if is_inext {
                                if let Some(&value) = table.array().get(index)
                                    && !value.is_nil()
                                {
                                    let next = index.saturating_add(1);
                                    set_r!(
                                        a.wrapping_add(2),
                                        Value::LightUserdata(next as u64, LU_TAG_ITERATOR)
                                    );
                                    set_r!(a.wrapping_add(3), Value::Number(next as f64));
                                    if nvars >= 2 {
                                        set_r!(a.wrapping_add(4), value);
                                    }
                                    pc = jump(pc, insn_d(insn));
                                } else {
                                    pc = pc.saturating_add(1);
                                }
                                continue;
                            }
                            match table.next_from(index) {
                                Some((next, key, value)) => {
                                    set_r!(
                                        a.wrapping_add(2),
                                        Value::LightUserdata(next as u64, LU_TAG_ITERATOR)
                                    );
                                    set_r!(a.wrapping_add(3), key);
                                    if nvars >= 2 {
                                        set_r!(a.wrapping_add(4), value);
                                    }
                                    pc = jump(pc, insn_d(insn));
                                }
                                None => pc = pc.saturating_add(1),
                            }
                            continue;
                        }
                        sync_pc!();
                        let ra = usize::from(a);
                        let call = base.saturating_add(ra).saturating_add(3);
                        let func = reg!(ra);
                        let state = reg!(ra.saturating_add(1));
                        let control = reg!(ra.saturating_add(2));
                        self.ensure_stack(call.saturating_add(3).saturating_add(MIN_STACK))?;
                        self.set(call.saturating_add(2), control);
                        self.set(call.saturating_add(1), state);
                        self.set(call, func);
                        self.exec.top = call.saturating_add(3);
                        // C++ `luaD_performcall`: counted, and yieldable.
                        let finish = Finish {
                            kind: FinishKind::ForGLoop {
                                a,
                                target: jump(pc, insn_d(insn)),
                            },
                            post: Post::Value,
                            pc: pc.saturating_add(1),
                            saved_top: frame_top,
                        };
                        let nresults = (aux & 0xff) as i32;
                        self.wait_then_call(finish, call, 2, nresults, CallMode::CountedYieldable)?;
                        continue 'frame;
                    }
                    o @ (op::FORGPREP_INEXT | op::FORGPREP_NEXT) => {
                        sync_pc!();
                        let ra = usize::from(a);
                        let safe = self.heap.table(self.closure_env(closure)).safeenv;
                        let state = reg!(ra.saturating_add(1));
                        let control = reg!(ra.saturating_add(2));
                        let builtin = safe
                            && matches!(state, Value::Table(_))
                            && if o == op::FORGPREP_INEXT {
                                matches!(control, Value::Number(n) if n == 0.0)
                            } else {
                                control.is_nil()
                            };
                        if builtin {
                            set_reg!(ra, Value::Nil);
                            set_reg!(
                                ra.saturating_add(2),
                                Value::LightUserdata(0, LU_TAG_ITERATOR)
                            );
                        } else if !matches!(reg!(ra), Value::Function(_)) {
                            return Err(self.type_error(reg!(ra), "iterate over"));
                        }
                        pc = jump_checked_tail!(insn_d(insn));
                    }
                    op::GETVARARGS => {
                        sync_pc!();
                        let frame = top_frame!();
                        let numparams = usize::from(protos.get(frame.lua_proto()).numparams);
                        let func = frame.func();
                        let n = base
                            .saturating_sub(func)
                            .saturating_sub(1)
                            .saturating_sub(numparams);
                        let from = base.saturating_sub(n);
                        let ra = base.saturating_add(usize::from(a));
                        if b == 0 {
                            self.ensure_stack(ra.saturating_add(n).saturating_add(MIN_STACK))?;
                            self.copy_slots(from, ra, n);
                            self.exec.top = ra.saturating_add(n);
                        } else {
                            let want = usize::from(b).saturating_sub(1);
                            let copy = want.min(n);
                            self.copy_slots(from, ra, copy);
                            self.fill_nil(ra.saturating_add(copy), ra.saturating_add(want));
                        }
                    }
                    op::JUMPXEQKNIL => {
                        let aux = aux!();
                        let hit = r!(a).is_nil();
                        pc = if hit != (aux >> 31 != 0) {
                            jump_checked!(insn_d(insn))
                        } else {
                            pc.saturating_add(1)
                        };
                        continue;
                    }
                    op::JUMPXEQKB => {
                        let aux = aux!();
                        let hit = matches!(r!(a), Value::Boolean(v) if v == (aux & 1 != 0));
                        pc = if hit != (aux >> 31 != 0) {
                            jump_checked!(insn_d(insn))
                        } else {
                            pc.saturating_add(1)
                        };
                        continue;
                    }
                    op::JUMPXEQKN => {
                        let aux = aux!();
                        let kv = kst!(aux & 0x00ff_ffff);
                        let hit =
                            matches!((r!(a), kv), (Value::Number(x), Value::Number(y)) if x == y);
                        pc = if hit != (aux >> 31 != 0) {
                            jump_checked!(insn_d(insn))
                        } else {
                            pc.saturating_add(1)
                        };
                        continue;
                    }
                    op::JUMPXEQKS => {
                        let aux = aux!();
                        let kv = kst!(aux & 0x00ff_ffff);
                        let hit =
                            matches!((r!(a), kv), (Value::String(x), Value::String(y)) if x == y);
                        pc = if hit != (aux >> 31 != 0) {
                            jump_checked!(insn_d(insn))
                        } else {
                            pc.saturating_add(1)
                        };
                        continue;
                    }
                    _ => {
                        self.exec.pc = pc;
                        return Err(self.runtime_error("invalid opcode"));
                    }
                }
                regs = window!();
            }
        }
    }

    /// C++ `luaH_resizearray`, charging growth to the memory budget.
    pub(crate) fn resize_array(&mut self, table: TableId, size: usize) -> VmResult<()> {
        self.heap
            .table_resize_array(table, size)
            .map_err(|e| self.table_error(e))
    }
}
