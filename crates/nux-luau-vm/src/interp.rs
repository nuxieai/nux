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

use crate::bytecode::{Proto, insn_a, insn_b, insn_c, insn_d, insn_e, insn_op, op};
use crate::call::{CallMode, Exit, Flow, Wait};
use crate::error::VmResult;
use crate::heap::{Function, LuaClosure, ProtoTable, Upval, Upvals};
use crate::hosted::Dispatch;
use crate::meta::{Arith, ConcatStep, Meta, MetaCall, Post};
use crate::native::NativeFn;
use crate::table::TM_FLAG_NAMECALL;
use crate::value::{FnId, LU_TAG_ITERATOR, StrId, TableId, UdId, Value};
use crate::vm::{Core, Frame, MIN_STACK, Tm, WINDOW};

/// Narrow a stack slot or bytecode PC to `u32` (matching `Frame::narrow`).
#[inline]
fn narrow_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The rest of an instruction that waits on a metamethod call: where its
/// frame continues and what it does with the result. Stored inline in
/// [`Wait::Op`] with `u32` slot/PC indices so metamethod dispatch never
/// heap-allocates.
pub(crate) struct Finish {
    pub(crate) kind: FinishKind,
    /// Applied to the call's first result first.
    pub(crate) post: Post,
    /// The instruction after this one.
    pub(crate) pc: u32,
    /// Caller's `exec.top` before the metamethod call (preserves narrowed
    /// multiret `top` across `NAMECALL`/`GETTABLE*` before `CALL B=0`).
    pub(crate) saved_top: u32,
}

pub(crate) enum FinishKind {
    /// Store the result in register `a`.
    Store(u8),
    /// `__newindex`: no result.
    Discard,
    /// A conditional jump: to `target` when the result's truth is `want`.
    Branch { want: bool, target: u32 },
    /// `CONCAT`: the result goes to `slot`, then the rest of the operands.
    Concat {
        a: u8,
        b: u8,
        slot: u32,
        total: u32,
        last: u32,
    },
    /// `NAMECALL` through `__index`: the method goes to `a`; nil is an error
    /// naming the constant `key`.
    NameCall { a: u8, key: u32 },
    /// `GETIMPORT`: `done` of the path's names are resolved.
    Import { a: u8, aux: u32, done: u32 },
    /// `FORGPREP` after `__iter`.
    IterPrep { a: u8 },
    /// `FORGLOOP` after the iterator call: to `target` unless it ended.
    ForGLoop { a: u8, target: u32 },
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

static NIL: Value = Value::Nil;

/// Formats and interns a `f64` for `FASTCALL1` `tostring(x)` without bloating
/// `run_frames`.
#[inline(never)]
fn fast_tostring_number(heap: &mut crate::heap::Heap, x: f64) -> Option<StrId> {
    let mut buf = [0u8; 32];
    heap.intern(crate::num::format_num_bytes(x, &mut buf)).ok()
}

#[inline(always)]
fn pack_env(env: TableId, safe: bool, meta_ok: bool, meta_gt1: bool) -> u64 {
    u64::from(env.0)
        | (u64::from(safe) << 32)
        | (u64::from(meta_ok) << 33)
        | (u64::from(meta_gt1) << 34)
}

#[inline(always)]
fn update_env(env_safe: u64, env: TableId, safe: bool) -> u64 {
    (env_safe & !((1u64 << 33) - 1)) | u64::from(env.0) | (u64::from(safe) << 32)
}

#[inline(always)]
fn env_id_of(env_safe: u64) -> TableId {
    TableId(env_safe as u32)
}

#[inline(always)]
fn env_is_safe(env_safe: u64) -> bool {
    (env_safe & (1 << 32)) != 0
}

#[inline(always)]
fn meta_chain_ok(env_safe: u64) -> bool {
    (env_safe & (1 << 33)) != 0
}

#[inline(always)]
fn meta_chain_gt1(env_safe: u64) -> bool {
    (env_safe & (1 << 34)) != 0
}

enum CallSlow {
    /// Stay in the running Lua frame; refresh `env_safe` and retake `regs`.
    SameFrame,
    /// Switched directly into another Lua frame at `(frame, env, next_pc)`.
    SwitchLua(Frame, TableId, usize),
    /// Re-enter `'frame: loop` (e.g. proto table changed or non-Lua frame on top).
    ReenterFrame,
    /// Exit `run_frames`.
    Exit(Exit),
}

#[inline(never)]
fn powf_ool(x: f64, y: f64) -> f64 {
    x.powf(y)
}

#[inline]
fn jump(pc: usize, offset: i32) -> usize {
    pc.wrapping_add_signed(offset as isize)
}

#[inline(always)]
fn number_ref(v: &Value) -> f64 {
    match *v {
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

/// Multi-hop (depth 2..7) `__index` table chain lookup for `GETTABLEKS` and
/// `NAMECALL` (1-hop `mt.__index` is checked inline in `run_frames`).
#[inline(never)]
fn index_str_chain_deep<'a>(
    heap: &'a crate::heap::Heap,
    max_meta_chain: u32,
    tm_index: StrId,
    mut cur_mt: TableId,
    key_id: StrId,
    ic: Option<&AtomicU16>,
) -> Option<&'a Value> {
    for _ in 2..max_meta_chain.min(8) {
        let mt_tbl = heap.table(cur_mt);
        match mt_tbl.get_str_hint(tm_index) {
            None => return Some(&NIL),
            Some(&Value::Table(idx_t)) => {
                let next_tbl = if idx_t == cur_mt {
                    mt_tbl
                } else {
                    heap.table(idx_t)
                };
                if let Some(mv) = next_tbl.get_str_cached_ref(key_id, ic) {
                    return Some(mv);
                }
                let Some(next_mt) = next_tbl.meta else {
                    return Some(&NIL);
                };
                cur_mt = next_mt;
            }
            Some(_) => return None,
        }
    }
    None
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
            Function::Lua(c) => *c.upvals.get(i).unwrap_or(&NIL),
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
    #[cold]
    #[inline(never)]
    fn missing_method(&mut self, receiver: Value, key: Value) -> crate::error::VmErr {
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
                pc: narrow_u32(pc),
                saved_top: narrow_u32(saved_top),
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
        self.exec.top = finish.saved_top as usize;
        // Errors below name the waiting instruction.
        self.exec.pc = savedpc;
        let v = self.apply_post(finish.post, result)?;
        let reg = |r: u8| base.saturating_add(usize::from(r));
        let mut next = finish.pc as usize;
        match finish.kind {
            FinishKind::Store(a) => self.set(reg(a), v),
            FinishKind::Discard => {}
            FinishKind::Branch { want, target } => {
                if v.truthy() == want {
                    next = target as usize;
                }
            }
            FinishKind::Concat {
                a,
                b,
                slot,
                total,
                last,
            } => {
                self.set(slot as usize, v);
                match self.concat_step(total as usize, last as usize)? {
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
                            slot: narrow_u32(slot),
                            total: narrow_u32(total),
                            last: narrow_u32(last),
                        };
                        self.push_meta(call, kind, finish.pc as usize)?;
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
                        self.push_meta(
                            call,
                            FinishKind::Import { a, aux, done },
                            finish.pc as usize,
                        )?;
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
                    next = target as usize;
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
                self.push_meta(
                    call,
                    FinishKind::Branch {
                        want,
                        target: narrow_u32(target),
                    },
                    next,
                )?;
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

    #[cold]
    #[inline(never)]
    fn fornloop_fallback(&mut self, a: u8, d: i32, base: usize, pc: usize) -> usize {
        let ra = base.wrapping_add(usize::from(a));
        let num = |v: Value| match v {
            Value::Number(n) => n,
            _ => 0.0,
        };
        let limit = num(self.get(ra));
        let step = num(self.get(base.wrapping_add(usize::from(a.wrapping_add(1)))));
        let idx_slot = base.wrapping_add(usize::from(a.wrapping_add(2)));
        let idx = num(self.get(idx_slot)) + step;
        self.set(idx_slot, Value::Number(idx));
        let run = if step > 0.0 {
            idx <= limit
        } else {
            limit <= idx
        };
        if run { jump(pc, d) } else { pc }
    }

    /// Out-of-line slow fallback for `FASTCALL` (variadic form). Returns the
    /// updated `pc`.
    #[inline(never)]
    fn op_fastcall_variadic(
        &mut self,
        id: u8,
        call_at: usize,
        call: u32,
        base: usize,
        frame_top: usize,
        pc: usize,
    ) -> usize {
        self.exec.pc = pc;
        let ra = base.wrapping_add(usize::from(insn_a(call)));
        let nparams = match insn_b(call) {
            0 => self.exec.top.saturating_sub(ra.wrapping_add(1)),
            nb => usize::from(nb).wrapping_sub(1),
        };
        let args = [
            self.get(ra.wrapping_add(1)),
            self.get(ra.wrapping_add(2)),
            self.get(ra.wrapping_add(3)),
        ];
        self.op_fastcall_slow(id, call_at, call, args, nparams, base, frame_top, pc)
    }

    /// Out-of-line slow fallback shared by all `FASTCALL*` forms. Returns the
    /// updated `pc`.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn op_fastcall_slow(
        &mut self,
        id: u8,
        call_at: usize,
        call: u32,
        args: [Value; 3],
        nparams: usize,
        base: usize,
        frame_top: usize,
        pc: usize,
    ) -> usize {
        self.exec.pc = pc;
        if let Some(fast) = crate::fastcall::entry(id) {
            let ra = base.wrapping_add(usize::from(insn_a(call)));
            let nresults = i32::from(insn_c(call)).wrapping_sub(1);
            if let Some(n) = (fast.f)(self, ra, nresults, args, nparams) {
                self.exec.top = if nresults < 0 {
                    ra.wrapping_add(n)
                } else {
                    frame_top
                };
                if fast.allocates {
                    self.safepoint();
                }
                return call_at.wrapping_add(1);
            }
        }
        pc
    }

    #[cold]
    #[inline(never)]
    fn op_getglobal_slow(
        &mut self,
        a: u8,
        env_id: TableId,
        key: Value,
        base: usize,
        pc: usize,
    ) -> VmResult<bool> {
        self.exec.pc = pc.wrapping_sub(1);
        let v = if self.limits.max_meta_chain > 0 {
            self.heap.table(env_id).get(key)
        } else {
            Value::Nil
        };
        if v.is_nil() {
            match self.get_table_step(Value::Table(env_id), key)? {
                Meta::Done(v) => self.set(base.wrapping_add(usize::from(a)), v),
                Meta::Call(call) => {
                    self.push_meta(call, FinishKind::Store(a), pc)?;
                    return Ok(false);
                }
            }
        } else {
            self.set(base.wrapping_add(usize::from(a)), v);
        }
        Ok(true)
    }

    #[cold]
    #[inline(never)]
    fn op_setglobal(
        &mut self,
        a: u8,
        env_id: TableId,
        key: Value,
        base: usize,
        pc: usize,
    ) -> VmResult<bool> {
        self.exec.pc = pc.wrapping_sub(1);
        let val = self.get(base.wrapping_add(usize::from(a)));
        match self.set_table_step(Value::Table(env_id), key, val)? {
            Meta::Done(_) => Ok(true),
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Discard, pc)?;
                Ok(false)
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn op_getimport_slow(
        &mut self,
        a: u8,
        env_id: TableId,
        k: &[Value],
        aux: u32,
        base: usize,
        pc: usize,
    ) -> VmResult<bool> {
        self.exec.pc = pc.wrapping_sub(1);
        // C++ `luaV_getimport` with `propagatenil` false.
        match self.import_steps(k, aux, 0, Value::Table(env_id))? {
            Ok(v) => {
                self.set(base.wrapping_add(usize::from(a)), v);
                Ok(true)
            }
            Err((call, done)) => {
                self.push_meta(call, FinishKind::Import { a, aux, done }, pc)?;
                Ok(false)
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn op_gettable_slow(&mut self, insn: u32, base: usize, pc: usize) -> VmResult<bool> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let b = insn_b(insn);
        let c = insn_c(insn);
        let rb = self.get(base.wrapping_add(usize::from(b)));
        let rc = self.get(base.wrapping_add(usize::from(c)));
        match self.get_table_step(rb, rc)? {
            Meta::Done(v) => {
                self.set(base.wrapping_add(usize::from(a)), v);
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Store(a), pc)?;
                Ok(false)
            }
        }
    }

    #[inline(never)]
    fn op_settable_slow(&mut self, insn: u32, base: usize, pc: usize) -> VmResult<bool> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let b = insn_b(insn);
        let c = insn_c(insn);
        let rb = self.get(base.wrapping_add(usize::from(b)));
        let rc = self.get(base.wrapping_add(usize::from(c)));
        let ra = self.get(base.wrapping_add(usize::from(a)));
        let epoch_before = self.heap.alloc_epoch();
        match self.set_table_step(rb, rc, ra)? {
            Meta::Done(_) => {
                if self.heap.alloc_epoch() != epoch_before {
                    self.safepoint();
                }
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Discard, pc)?;
                Ok(false)
            }
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn op_gettableks_slow(
        &mut self,
        host: &mut dyn Dispatch,
        a: u8,
        b: u8,
        key: Value,
        missed: Option<TableId>,
        base: usize,
        pc: usize,
    ) -> VmResult<bool> {
        self.exec.pc = pc.wrapping_sub(1);
        let object = self.get(base.wrapping_add(usize::from(b)));
        // Lane 6: a userdata tag's direct-field getter
        // (`LuauDirectFieldGet`), before `__index`.
        if let Value::Userdata(ud) = object
            && let Some(v) = self.direct_field(host, ud, key)
        {
            self.set(base.wrapping_add(usize::from(a)), v);
            return Ok(true);
        }
        if let Value::Vector(v) = object
            && let Some(x) = self.vector_component(v, key)
        {
            self.set(base.wrapping_add(usize::from(a)), Value::Number(x));
            return Ok(true);
        }
        let step = match missed {
            Some(t) => self.get_table_miss_step(t, key)?,
            None => self.get_table_step(object, key)?,
        };
        match step {
            Meta::Done(v) => {
                self.set(base.wrapping_add(usize::from(a)), v);
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Store(a), pc)?;
                Ok(false)
            }
        }
    }

    #[inline(never)]
    fn op_settableks_slow(
        &mut self,
        a: u8,
        b: u8,
        key: Value,
        base: usize,
        pc: usize,
    ) -> VmResult<bool> {
        self.exec.pc = pc.wrapping_sub(1);
        let rb = self.get(base.wrapping_add(usize::from(b)));
        let ra = self.get(base.wrapping_add(usize::from(a)));
        let epoch_before = self.heap.alloc_epoch();
        match self.set_table_step(rb, key, ra)? {
            Meta::Done(_) => {
                if self.heap.alloc_epoch() != epoch_before {
                    self.safepoint();
                }
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Discard, pc)?;
                Ok(false)
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn op_gettablen_slow(&mut self, insn: u32, base: usize, pc: usize) -> VmResult<bool> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let b = insn_b(insn);
        let c = insn_c(insn);
        let key = Value::Number(f64::from(c) + 1.0);
        let rb = self.get(base.wrapping_add(usize::from(b)));
        match self.get_table_step(rb, key)? {
            Meta::Done(v) => {
                self.set(base.wrapping_add(usize::from(a)), v);
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Store(a), pc)?;
                Ok(false)
            }
        }
    }

    #[inline(never)]
    fn op_settablen_slow(&mut self, insn: u32, base: usize, pc: usize) -> VmResult<bool> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let b = insn_b(insn);
        let c = insn_c(insn);
        let key = Value::Number(f64::from(c) + 1.0);
        let rb = self.get(base.wrapping_add(usize::from(b)));
        let ra = self.get(base.wrapping_add(usize::from(a)));
        let epoch_before = self.heap.alloc_epoch();
        match self.set_table_step(rb, key, ra)? {
            Meta::Done(_) => {
                if self.heap.alloc_epoch() != epoch_before {
                    self.safepoint();
                }
                Ok(true)
            }
            Meta::Call(call) => {
                self.push_meta(call, FinishKind::Discard, pc)?;
                Ok(false)
            }
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn op_newclosure(
        &mut self,
        insn: u32,
        protos: &ProtoTable,
        proto: &Proto,
        code: &[u32],
        closure: FnId,
        env_id: TableId,
        base: usize,
        mut pc: usize,
    ) -> VmResult<usize> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let Some(&child_id) = usize::try_from(insn_d(insn))
            .ok()
            .and_then(|i| proto.children().get(i))
        else {
            return Err(self.runtime_error("invalid child prototype"));
        };
        let nups = usize::from(protos.get(child_id).nups);
        // Fast path for 1- or 2-upval closures with non-ref, non-self captures:
        // populate `Upvals::{One,Two}` directly before `new_function`, avoiding
        // a second arena lookup and `[Value::Nil; 8]` scratch array.
        if nups == 1 {
            let c0 = code.get(pc).copied().unwrap_or(0);
            let k0 = insn_a(c0);
            let ub0 = insn_b(c0);
            if k0 != CAPTURE_REF && !(k0 == CAPTURE_VAL && ub0 == a) {
                let u0 = if k0 == CAPTURE_VAL {
                    self.get(base.wrapping_add(usize::from(ub0)))
                } else {
                    self.closure_upval_raw(closure, usize::from(ub0))
                };
                let f = self.heap.new_function(Function::Lua(LuaClosure {
                    proto_id: child_id,
                    env: env_id,
                    upvals: Upvals::One(u0),
                }))?;
                self.set(base.wrapping_add(usize::from(a)), Value::Function(f));
                self.safepoint();
                return Ok(pc.wrapping_add(1));
            }
        } else if nups == 2 {
            let c0 = code.get(pc).copied().unwrap_or(0);
            let c1 = code.get(pc.wrapping_add(1)).copied().unwrap_or(0);
            let (k0, ub0) = (insn_a(c0), insn_b(c0));
            let (k1, ub1) = (insn_a(c1), insn_b(c1));
            if k0 != CAPTURE_REF
                && k1 != CAPTURE_REF
                && !(k0 == CAPTURE_VAL && ub0 == a)
                && !(k1 == CAPTURE_VAL && ub1 == a)
            {
                let u0 = if k0 == CAPTURE_VAL {
                    self.get(base.wrapping_add(usize::from(ub0)))
                } else {
                    self.closure_upval_raw(closure, usize::from(ub0))
                };
                let u1 = if k1 == CAPTURE_VAL {
                    self.get(base.wrapping_add(usize::from(ub1)))
                } else {
                    self.closure_upval_raw(closure, usize::from(ub1))
                };
                let f = self.heap.new_function(Function::Lua(LuaClosure {
                    proto_id: child_id,
                    env: env_id,
                    upvals: Upvals::Two([u0, u1]),
                }))?;
                self.set(base.wrapping_add(usize::from(a)), Value::Function(f));
                self.safepoint();
                return Ok(pc.wrapping_add(2));
            }
        }
        let closure_value = LuaClosure {
            proto_id: child_id,
            env: env_id,
            upvals: Upvals::nil(nups),
        };
        let f = self.heap.new_function(Function::Lua(closure_value))?;
        // As upstream: the closure is in its register before the
        // captures run, so a local function that captures itself
        // by value sees itself and stays rooted across `find_upval`.
        self.set(base.wrapping_add(usize::from(a)), Value::Function(f));
        if nups > 0 {
            if nups <= 8 {
                let mut captured = [Value::Nil; 8];
                for ui in 0..nups {
                    let capture = code.get(pc).copied().unwrap_or(0);
                    pc = pc.wrapping_add(1);
                    let ub = insn_b(capture);
                    let uv = match insn_a(capture) {
                        CAPTURE_VAL => self.get(base.wrapping_add(usize::from(ub))),
                        CAPTURE_REF => {
                            Value::UpRef(self.find_upval(base.wrapping_add(usize::from(ub)))?)
                        }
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
                    let capture = code.get(pc).copied().unwrap_or(0);
                    pc = pc.wrapping_add(1);
                    let ub = insn_b(capture);
                    let uv = match insn_a(capture) {
                        CAPTURE_VAL => self.get(base.wrapping_add(usize::from(ub))),
                        CAPTURE_REF => {
                            Value::UpRef(self.find_upval(base.wrapping_add(usize::from(ub)))?)
                        }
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
        Ok(pc)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn op_dupclosure_slow(
        &mut self,
        a: u8,
        kv: Value,
        code: &[u32],
        closure: FnId,
        env_id: TableId,
        base: usize,
        pc: usize,
    ) -> VmResult<usize> {
        self.exec.pc = pc;
        let Value::Function(kid) = kv else {
            return Err(self.runtime_error("invalid closure constant"));
        };
        let (kproto_id, kenv, nups, kpreload) = match self.heap.function(kid) {
            Function::Lua(kc) => (kc.proto_id, kc.env, kc.upvals.len(), kc.upvals.is_preload()),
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
        self.set(base.wrapping_add(usize::from(a)), Value::Function(ncl));
        if ncl == kid
            && kpreload
            && let Function::Lua(c) = self.heap.function_mut_if(ncl, false)
        {
            c.upvals.materialize_preload();
        }
        let mut ui = 0usize;
        while ui < nups {
            let capture = code.get(pc.wrapping_add(ui)).copied().unwrap_or(0);
            let ub = insn_b(capture);
            let uv = if insn_a(capture) == CAPTURE_VAL {
                self.get(base.wrapping_add(usize::from(ub)))
            } else {
                self.closure_upval_raw(closure, usize::from(ub))
            };
            if ncl == kid {
                if self.closure_upval_raw(ncl, ui).raw_eq(uv) {
                    ui = ui.wrapping_add(1);
                    continue;
                }
                if !kpreload {
                    ncl = fresh(self)?;
                    self.set(base.wrapping_add(usize::from(a)), Value::Function(ncl));
                    ui = 0;
                    continue;
                }
            }
            if let Some(slot) = self.closure_upval_slot(ncl, ui) {
                *slot = uv;
            }
            ui = ui.wrapping_add(1);
        }
        let next_pc = pc.wrapping_add(nups);
        if ncl != kid {
            self.safepoint();
        }
        Ok(next_pc)
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn op_namecall_slow(
        &mut self,
        a: u8,
        b: u8,
        kidx: u32,
        key: Value,
        base: usize,
        pc: usize,
    ) -> VmResult<bool> {
        self.exec.pc = pc.wrapping_sub(1);
        let rb = self.get(base.wrapping_add(usize::from(b)));
        let ra = base.wrapping_add(usize::from(a));
        if self.limits.max_meta_chain > 0
            && let Value::Table(t) = rb
        {
            let v = self.heap.table(t).get(key);
            self.set(ra.wrapping_add(1), rb);
            let v = if v.is_nil() {
                match self.get_table_miss_step(t, key)? {
                    Meta::Done(v) => v,
                    Meta::Call(call) => {
                        self.push_meta(call, FinishKind::NameCall { a, key: kidx }, pc)?;
                        return Ok(false);
                    }
                }
            } else {
                v
            };
            self.set(ra, v);
            if v.is_nil() {
                return Err(self.missing_method(rb, key));
            }
        } else if let Some(f) = self.fast_tm(self.metatable(rb), Tm::NameCall) {
            self.set(ra.wrapping_add(1), rb);
            self.set(ra, f);
            if let Value::String(name) = key {
                self.namecall = Some(name);
            }
        } else {
            self.set(ra.wrapping_add(1), rb);
            let v = match self.get_table_step(rb, key)? {
                Meta::Done(v) => v,
                Meta::Call(call) => {
                    self.push_meta(call, FinishKind::NameCall { a, key: kidx }, pc)?;
                    return Ok(false);
                }
            };
            self.set(ra, v);
            // Upstream raises this when the CALL after a NAMECALL finds nil,
            // for any receiver.
            if v.is_nil() {
                return Err(self.missing_method(rb, key));
            }
        }
        Ok(true)
    }

    #[inline(never)]
    fn call_format_fast(
        &mut self,
        callee: usize,
        nargs: usize,
        nresults: i32,
        frame_top: usize,
    ) -> bool {
        let need = callee
            .saturating_add(1)
            .saturating_add(nargs)
            .saturating_add(MIN_STACK);
        if self.exec.frames.len().saturating_add(1) < self.limits.max_calls
            && need <= self.exec.stack.len()
            && need <= self.limits.max_stack_slots
            && let Some(str_id) = crate::libs::string::format_fast(self, callee, nargs)
        {
            if let Ok(want) = usize::try_from(nresults) {
                if want >= 1 {
                    self.set(callee, Value::String(str_id));
                    if want > 1 {
                        self.fill_nil(callee.wrapping_add(1), callee.wrapping_add(want));
                    }
                }
                self.exec.top = frame_top;
            } else {
                self.set(callee, Value::String(str_id));
                self.exec.top = callee.wrapping_add(1);
            }
            self.safepoint();
            true
        } else {
            false
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn op_call_slow(
        &mut self,
        host: &mut dyn Dispatch,
        protos: &ProtoTable,
        callee: usize,
        nargs: usize,
        nresults: i32,
        frame_top: usize,
        pc: usize,
    ) -> VmResult<CallSlow> {
        if let Value::Function(id) = self.get(callee) {
            match self.heap.function(id) {
                Function::Lua(lua) => {
                    let callee_env = lua.env;
                    self.exec.pc = pc;
                    self.exec.top = callee.wrapping_add(1).wrapping_add(nargs);
                    self.enter_lua(callee, id, nargs, nresults)?;
                    let frame = self.exec.frames.last().copied().unwrap_or_default();
                    return Ok(CallSlow::SwitchLua(frame, callee_env, 0));
                }
                Function::Native(native) => match native.func {
                    NativeFn::Sort(_) => {
                        let need = callee
                            .saturating_add(1)
                            .saturating_add(nargs)
                            .saturating_add(MIN_STACK);
                        if self.exec.frames.len().saturating_add(1) < self.limits.max_calls
                            && need <= self.exec.stack.len()
                            && need <= self.limits.max_stack_slots
                            && crate::libs::sort::sort_fast(self, callee, nargs).is_some()
                        {
                            if let Ok(want) = usize::try_from(nresults) {
                                if want > 0 {
                                    self.fill_nil(callee, callee.wrapping_add(want));
                                }
                                self.exec.top = frame_top;
                            } else {
                                self.exec.top = callee;
                            }
                            self.safepoint();
                            return Ok(CallSlow::SameFrame);
                        }
                    }
                    NativeFn::Plain(_)
                    | NativeFn::MathRandom(_)
                    | NativeFn::Interruptible(_)
                    | NativeFn::HostPlain(..)
                    | NativeFn::Resumable(_)
                    | NativeFn::Pcall(_)
                    | NativeFn::Xpcall(_)
                    | NativeFn::Format(_)
                    | NativeFn::TableFind(_)
                    | NativeFn::CoResume(_)
                    | NativeFn::CoWrap(_)
                    | NativeFn::CoYield(_)
                    | NativeFn::HostFull(..) => {}
                },
            }
        }
        self.exec.pc = pc;
        self.exec.top = callee.wrapping_add(1).wrapping_add(nargs);
        self.push_call(callee, nargs, nresults, CallMode::Plain)?;
        if self.exec.frames.last().is_some_and(|f| f.has(Frame::LUA)) {
            return Ok(CallSlow::ReenterFrame);
        }
        match self.step_native(host)? {
            Flow::Inline => {
                if !std::ptr::eq(protos, self.heap.proto_table().as_ref()) {
                    return Ok(CallSlow::ReenterFrame);
                }
                Ok(CallSlow::SameFrame)
            }
            Flow::Continue => Ok(CallSlow::ReenterFrame),
            Flow::Exit(exit) => Ok(CallSlow::Exit(exit)),
        }
    }

    #[inline(never)]
    fn op_return_slow(&mut self, ra: usize, n: usize, pc: usize) -> VmResult<CallSlow> {
        self.exec.pc = pc;
        let Some((done, pending)) = self.exec.frames.pop() else {
            return Ok(CallSlow::Exit(Exit::Returned));
        };
        self.move_results(done.func(), ra, n, done.nresults())?;
        match self.deliver(done, pending)? {
            Flow::Exit(exit) => Ok(CallSlow::Exit(exit)),
            Flow::Inline => {
                if let Some(caller) = self.exec.frames.last().copied()
                    && caller.has(Frame::LUA)
                {
                    let caller_env = self.closure_env(caller.closure);
                    return Ok(CallSlow::SwitchLua(caller, caller_env, caller.savedpc()));
                }
                Ok(CallSlow::ReenterFrame)
            }
            Flow::Continue => Ok(CallSlow::ReenterFrame),
        }
    }

    #[inline(never)]
    fn op_concat(&mut self, insn: u32, base: usize, pc: usize) -> VmResult<bool> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let b = insn_b(insn);
        let c = insn_c(insn);
        let total = usize::from(c)
            .saturating_sub(usize::from(b))
            .saturating_add(1);
        match self.concat_step(total, base.wrapping_add(usize::from(c)))? {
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
                    slot: narrow_u32(slot),
                    total: narrow_u32(total),
                    last: narrow_u32(last),
                };
                self.push_meta(call, kind, pc)?;
                return Ok(false);
            }
        }
        let v = self.get(base.wrapping_add(usize::from(b)));
        self.set(base.wrapping_add(usize::from(a)), v);
        self.safepoint();
        Ok(true)
    }

    #[inline(never)]
    fn op_newtable(&mut self, insn: u32, aux: u32, base: usize, pc: usize) -> VmResult<()> {
        self.exec.pc = pc.wrapping_sub(1);
        let a = insn_a(insn);
        let b = insn_b(insn);
        let narray = aux as usize;
        let nhash = if b == 0 {
            0
        } else {
            1usize
                .checked_shl(u32::from(b).wrapping_sub(1))
                .unwrap_or(usize::MAX)
        };
        let t = self.new_table(narray, nhash)?;
        self.set(base.wrapping_add(usize::from(a)), Value::Table(t));
        self.safepoint();
        Ok(())
    }

    #[inline(never)]
    fn op_duptable(&mut self, a: u8, tmpl: Value, base: usize, pc: usize) -> VmResult<()> {
        self.exec.pc = pc;
        let Value::Table(template) = tmpl else {
            return Err(self.runtime_error("invalid table constant"));
        };
        // Charged before it is built (`Heap::clone_table`).
        let t = self.heap.clone_table(template)?;
        self.set(base.wrapping_add(usize::from(a)), Value::Table(t));
        self.safepoint();
        Ok(())
    }

    #[inline(never)]
    fn op_setlist(
        &mut self,
        insn: u32,
        aux: u32,
        base: usize,
        frame_top: usize,
        pc: usize,
    ) -> VmResult<()> {
        self.exec.pc = pc.wrapping_sub(1);
        let a = insn_a(insn);
        let b = insn_b(insn);
        let c = insn_c(insn);
        let index = aux as usize;
        let first = base.wrapping_add(usize::from(b));
        let count = if c == 0 {
            let n = self.exec.top.saturating_sub(first);
            self.exec.top = frame_top;
            n
        } else {
            usize::from(c).wrapping_sub(1)
        };
        // C++ skips a non-table (a guard against forged bytecode); so does this.
        if let Value::Table(t) = self.get(base.wrapping_add(usize::from(a)))
            && let Some(start) = index.checked_sub(1)
        {
            // Compiled code only fills fresh tables; forged code must not write a sandboxed one.
            if self.heap.table(t).readonly {
                return Err(self.runtime_error("attempt to modify a readonly table"));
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
                    let _ = self
                        .heap
                        .table_set_array_slot(t, start.saturating_add(i), v);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn op_forgprep(
        &mut self,
        host: &mut dyn Dispatch,
        insn: u32,
        base: usize,
        frame_top: usize,
        pc: usize,
    ) -> VmResult<Option<usize>> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let slot = base.wrapping_add(usize::from(a));
        let ra = self.get(slot);
        if !matches!(ra, Value::Function(_)) {
            // C++ reads `__iter` and `__call` from tables and full userdata only.
            let mt = match ra {
                Value::Table(t) => self.heap.table(t).meta,
                Value::Userdata(u) => self.heap.userdata(u).meta,
                _ => None,
            };
            if let Some(f) = self.fast_tm(mt, Tm::Iter) {
                self.set(slot.wrapping_add(1), ra);
                self.set(slot, f);
                self.exec.top = slot.wrapping_add(2);
                let finish = Finish {
                    kind: FinishKind::IterPrep { a },
                    post: Post::Value,
                    pc: narrow_u32(jump(pc, insn_d(insn))),
                    saved_top: narrow_u32(frame_top),
                };
                self.wait_then_call(finish, slot, 1, 3, CallMode::Counted)?;
                return Ok(None);
            } else if self.fast_tm(mt, Tm::Call).is_some() {
                // Called by FORGLOOP.
            } else if matches!(ra, Value::Table(_)) {
                self.set(slot.wrapping_add(1), ra);
                self.set(
                    slot.wrapping_add(2),
                    Value::LightUserdata(0, LU_TAG_ITERATOR),
                );
                self.set(slot, Value::Nil);
            } else {
                return Err(self.type_error(ra, "iterate over"));
            }
        }
        let d = insn_d(insn);
        if d < 0 && self.interrupt_on {
            self.interrupt_at(host, pc)?;
        }
        Ok(Some(jump(pc, d)))
    }

    #[cold]
    #[inline(never)]
    fn op_forgloop_slow(
        &mut self,
        insn: u32,
        aux: u32,
        base: usize,
        frame_top: usize,
        pc: usize,
    ) -> VmResult<()> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let ra = base.wrapping_add(usize::from(a));
        let call = ra.wrapping_add(3);
        let func = self.get(ra);
        let state = self.get(ra.wrapping_add(1));
        let control = self.get(ra.wrapping_add(2));
        self.ensure_stack(call.saturating_add(3).saturating_add(MIN_STACK))?;
        self.set(call.wrapping_add(2), control);
        self.set(call.wrapping_add(1), state);
        self.set(call, func);
        self.exec.top = call.wrapping_add(3);
        // C++ `luaD_performcall`: counted, and yieldable.
        let finish = Finish {
            kind: FinishKind::ForGLoop {
                a,
                target: narrow_u32(jump(pc, insn_d(insn))),
            },
            post: Post::Value,
            pc: narrow_u32(pc.wrapping_add(1)),
            saved_top: narrow_u32(frame_top),
        };
        let nresults = (aux & 0xff) as i32;
        self.wait_then_call(finish, call, 2, nresults, CallMode::CountedYieldable)
    }

    #[inline(never)]
    fn op_getvarargs(&mut self, insn: u32, numparams: u8, base: usize, pc: usize) -> VmResult<()> {
        self.exec.pc = pc;
        let a = insn_a(insn);
        let b = insn_b(insn);
        let func = self.exec.frames.last().map_or(0, Frame::func);
        let n = base
            .saturating_sub(func)
            .saturating_sub(1)
            .saturating_sub(usize::from(numparams));
        let from = base.saturating_sub(n);
        let ra = base.wrapping_add(usize::from(a));
        if b == 0 {
            self.ensure_stack(ra.saturating_add(n).saturating_add(MIN_STACK))?;
            self.copy_slots(from, ra, n);
            self.exec.top = ra.wrapping_add(n);
        } else {
            let want = usize::from(b).wrapping_sub(1);
            let copy = want.min(n);
            self.copy_slots(from, ra, copy);
            self.fill_nil(ra.wrapping_add(copy), ra.wrapping_add(want));
        }
        Ok(())
    }

    /// Runs the frame stack until `execute`'s frame returns, the thread
    /// finishes, or the main thread yields to the host.
    pub(crate) fn run_frames(&mut self, host: &mut dyn Dispatch) -> VmResult<Exit> {
        // The prototypes, held for the loop (heap.rs, "Prototypes"). Nothing
        // the loop runs adds one, but a newer table is picked up anyway.
        let mut protos = std::sync::Arc::clone(self.heap.proto_table());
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
            // dispatch loop; everything else re-enters this loop. Keep all
            // cold/slow arms outlined so the hot loop's live state stays in
            // callee-saved registers with zero per-instruction stack reloads.
            let mut proto = protos.get(proto_id);
            let mut closure = frame.closure;
            let env_init = self.closure_env(closure);
            let mut env_safe = pack_env(
                env_init,
                self.heap.table(env_init).safeenv,
                self.limits.max_meta_chain > 0,
                self.limits.max_meta_chain > 1,
            );
            let mut base = frame.base();
            let mut frame_top = frame.top();
            let mut pc = frame.savedpc();
            let mut code: &[u32] = &proto.code;

            // Switches the locals to frame `$frame` running `$proto` with
            // environment `$env` from `$pc`.
            macro_rules! switch_to {
                ($frame:expr, $proto:expr, $env:expr, $pc:expr) => {{
                    let frame: Frame = $frame;
                    let next_proto = $proto;
                    let next_env: TableId = $env;
                    proto = next_proto;
                    closure = frame.closure;
                    if next_env != env_id_of(env_safe) {
                        env_safe =
                            update_env(env_safe, next_env, self.heap.table(next_env).safeenv);
                    }
                    base = frame.base();
                    frame_top = frame.top();
                    pc = $pc;
                    code = &next_proto.code;
                }};
            }
            // Refreshes `env_safe` for the running closure after a native call
            // that might have run `getfenv`, `setfenv`, or host `set_safeenv`.
            macro_rules! refresh_env {
                () => {{
                    let cur_env = self.closure_env(closure);
                    env_safe = update_env(env_safe, cur_env, self.heap.table(cur_env).safeenv);
                }};
            }
            macro_rules! kst {
                ($i:expr) => {
                    *proto.k.get($i as usize).unwrap_or(&NIL)
                };
            }
            macro_rules! kst_ref {
                ($i:expr) => {
                    proto.k.get($i as usize).unwrap_or(&NIL)
                };
            }
            macro_rules! aux {
                () => {
                    code.get(pc).copied().unwrap_or(0)
                };
            }
            // The running frame's register window
            // (docs/luau-safe-vm-register-window.md, 4.1): a borrow of the
            // 256 stack slots from `base`, which every Lua frame has
            // (`Core::ensure_frame`). Taken here and at the bottom of the
            // loop after any general arm.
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
            macro_rules! r_ref {
                ($i:expr) => {
                    regs.get(usize::from($i)).unwrap_or(&NIL)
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
            macro_rules! copy_r {
                ($i:expr, $src:expr) => {{
                    if let Some(slot) = regs.get_mut(usize::from($i)) {
                        *slot = *$src;
                    }
                }};
            }
            macro_rules! sync_pc {
                () => {
                    self.exec.pc = pc
                };
            }
            macro_rules! arith_mod {
                ($insn:ident, $a:expr, $x:expr, $y:expr) => {{
                    if let (&Value::Number(p), &Value::Number(q)) = ($x, $y) {
                        set_r!($a, Value::Number(p - (p / q).floor() * q));
                        continue;
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, &proto.k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! arith_vv {
                ($insn:ident, $a:expr, $op:tt, $x:expr, $y:expr) => {{
                    match ($x, $y) {
                        (&Value::Number(p), &Value::Number(q)) => {
                            set_r!($a, Value::Number(p $op q));
                            continue;
                        }
                        (&Value::Vector([x0, y0, z0]), &Value::Vector([x1, y1, z1])) => {
                            set_r!($a, Value::Vector([x0 $op x1, y0 $op y1, z0 $op z1]));
                            continue;
                        }
                        _ => {}
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, &proto.k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! arith_vvn {
                ($insn:ident, $a:expr, $op:tt, $x:expr, $y:expr) => {{
                    match ($x, $y) {
                        (&Value::Number(p), &Value::Number(q)) => {
                            set_r!($a, Value::Number(p $op q));
                            continue;
                        }
                        (&Value::Vector([x0, y0, z0]), &Value::Vector([x1, y1, z1])) => {
                            set_r!($a, Value::Vector([x0 $op x1, y0 $op y1, z0 $op z1]));
                            continue;
                        }
                        (&Value::Vector([x0, y0, z0]), &Value::Number(n)) => {
                            let n = n as f32;
                            set_r!($a, Value::Vector([x0 $op n, y0 $op n, z0 $op n]));
                            continue;
                        }
                        (&Value::Number(n), &Value::Vector([x0, y0, z0])) => {
                            let n = n as f32;
                            set_r!($a, Value::Vector([n $op x0, n $op y0, n $op z0]));
                            continue;
                        }
                        _ => {}
                    }
                    sync_pc!();
                    if !self.arith_tail($insn, &proto.k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! arith_idiv {
                ($insn:ident, $a:expr, $x:expr, $y:expr) => {{
                    match ($x, $y) {
                        (&Value::Number(p), &Value::Number(q)) => {
                            set_r!($a, Value::Number((p / q).floor()));
                            continue;
                        }
                        (&Value::Vector([x0, y0, z0]), &Value::Vector([x1, y1, z1])) => {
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
                        (&Value::Vector([x0, y0, z0]), &Value::Number(n)) => {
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
                        (&Value::Number(n), &Value::Vector([x0, y0, z0])) => {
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
                    if !self.arith_tail($insn, &proto.k, pc)? {
                        continue 'frame;
                    }
                }};
            }
            macro_rules! compare_tail {
                ($insn:ident, $aux:expr) => {{
                    sync_pc!();
                    match self.compare_tail($insn, $aux, pc)? {
                        Some(next) => {
                            if next < pc && self.interrupt_on {
                                self.interrupt_at(host, pc)?;
                            }
                            pc = next;
                        }
                        None => continue 'frame,
                    }
                }};
            }
            // Jump with backward-edge interrupt check. On the hot path
            // (`d >= 0 || !interrupt_on`), continues directly without
            // retaking `regs`; on the cold interrupt path, falls out of the
            // match to the single `regs = window!()` at the bottom of `loop`.
            macro_rules! jump_checked_continue {
                ($offset:expr) => {{
                    let d = $offset;
                    if d < 0 && self.interrupt_on {
                        self.interrupt_at(host, pc)?;
                        pc = jump(pc, d);
                    } else {
                        pc = jump(pc, d);
                        continue;
                    }
                }};
            }

            loop {
                let Some(&insn) = code.get(pc) else {
                    self.exec.pc = pc;
                    return Err(self.runtime_error("execution ran past the end of the function"));
                };
                pc = pc.wrapping_add(1);
                // Register arms end in `continue`; general arms fall through
                // to the single `regs = window!()` below.
                match insn_op(insn) {
                    op::NOP | op::COVERAGE | op::PREPVARARGS | op::CAPTURE => continue,
                    op::FASTCALL => {
                        if !env_is_safe(env_safe) {
                            continue;
                        }
                        let call_at = pc.wrapping_add(usize::from(insn_c(insn)));
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        pc = self.op_fastcall_variadic(
                            insn_a(insn),
                            call_at,
                            call,
                            base,
                            frame_top,
                            pc,
                        );
                    }
                    op::FASTCALL1 => {
                        if !env_is_safe(env_safe) {
                            continue;
                        }
                        let call_at = pc.wrapping_add(usize::from(insn_c(insn)));
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a = insn_a(insn);
                        let a0 = r_ref!(insn_b(insn));
                        let nres_byte = insn_c(call);
                        if a == 1 && nres_byte == 1 && a0.truthy() {
                            self.exec.top = frame_top;
                            pc = call_at.wrapping_add(1);
                            continue;
                        }
                        if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline1(
                                a,
                                a0,
                                &self.heap,
                                &self.type_names,
                                &self.tm_names,
                                self.string_meta,
                                self.vector_meta,
                            )
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.wrapping_add(usize::from(ra)).wrapping_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.wrapping_add(1);
                            continue;
                        }
                        let val0 = *a0;
                        if a == 57 && nres_byte == 2 {
                            if let Some(f) = self.exec.frames.last()
                                && let Some(n) = base
                                    .checked_sub(f.func())
                                    .and_then(|d| d.checked_sub(1))
                                    .and_then(|d| d.checked_sub(usize::from(proto.numparams)))
                            {
                                match val0 {
                                    Value::String(s)
                                        if s == self.str_hash
                                            || self.heap.str_bytes(s).first() == Some(&b'#') =>
                                    {
                                        set_r!(insn_a(call), Value::Number(n as f64));
                                        self.exec.top = frame_top;
                                        pc = call_at.wrapping_add(1);
                                        continue;
                                    }
                                    Value::Number(x) => {
                                        let idx = (x as i32).wrapping_sub(1) as u32;
                                        if (idx as usize) < n {
                                            let ra = base.wrapping_add(usize::from(insn_a(call)));
                                            let first = base.wrapping_sub(n);
                                            let v = self.get(first.wrapping_add(idx as usize));
                                            self.set(ra, v);
                                            self.exec.top = frame_top;
                                            pc = call_at.wrapping_add(1);
                                            // Falls through to `regs = window!()`.
                                            let _ = ();
                                        } else {
                                            let args = [val0, Value::Nil, Value::Nil];
                                            pc = self.op_fastcall_slow(
                                                a, call_at, call, args, 1, base, frame_top, pc,
                                            );
                                        }
                                    }
                                    _ => {
                                        let args = [val0, Value::Nil, Value::Nil];
                                        pc = self.op_fastcall_slow(
                                            a, call_at, call, args, 1, base, frame_top, pc,
                                        );
                                    }
                                }
                            } else {
                                let args = [val0, Value::Nil, Value::Nil];
                                pc = self.op_fastcall_slow(
                                    a, call_at, call, args, 1, base, frame_top, pc,
                                );
                            }
                        } else if a == 63 && nres_byte <= 2 {
                            let str_id = match val0 {
                                Value::String(s) => Some(s),
                                Value::Nil => {
                                    Some(self.type_names.first().copied().unwrap_or_default())
                                }
                                Value::Boolean(b) => {
                                    Some(if b { self.str_true } else { self.str_false })
                                }
                                Value::Number(x)
                                    if !self.heap.budget.has_limit()
                                        && self.heap.total_bytes() < self.heap.gc.threshold =>
                                {
                                    fast_tostring_number(&mut self.heap, x)
                                }
                                _ => None,
                            };
                            if let Some(s) = str_id {
                                let ra = insn_a(call);
                                set_r!(ra, Value::String(s));
                                self.exec.top = if nres_byte == 0 {
                                    base.wrapping_add(usize::from(ra)).wrapping_add(1)
                                } else {
                                    frame_top
                                };
                                pc = call_at.wrapping_add(1);
                                if self.heap.total_bytes() >= self.heap.gc.threshold
                                    || self.heap.budget.has_limit()
                                {
                                    sync_pc!();
                                    self.safepoint();
                                } else {
                                    continue;
                                }
                            } else {
                                let args = [val0, Value::Nil, Value::Nil];
                                pc = self.op_fastcall_slow(
                                    a, call_at, call, args, 1, base, frame_top, pc,
                                );
                            }
                        } else if a == 53 && nres_byte == 0 {
                            let ra = base.wrapping_add(usize::from(insn_a(call)));
                            if let Some(n) = crate::libs::table::fast_unpack1(self, ra, val0) {
                                self.exec.top = ra.wrapping_add(n);
                                pc = call_at.wrapping_add(1);
                            } else {
                                let args = [val0, Value::Nil, Value::Nil];
                                pc = self.op_fastcall_slow(
                                    a, call_at, call, args, 1, base, frame_top, pc,
                                );
                            }
                        } else {
                            let args = [val0, Value::Nil, Value::Nil];
                            pc = self
                                .op_fastcall_slow(a, call_at, call, args, 1, base, frame_top, pc);
                        }
                    }
                    o @ (op::FASTCALL2 | op::FASTCALL2K) => {
                        let aux = aux!();
                        pc = pc.wrapping_add(1);
                        if !env_is_safe(env_safe) {
                            continue;
                        }
                        let call_at = pc.wrapping_add(usize::from(insn_c(insn))).wrapping_sub(1);
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a = insn_a(insn);
                        let a0 = r_ref!(insn_b(insn));
                        let a1 = if o == op::FASTCALL2 {
                            r_ref!(aux as u8)
                        } else {
                            kst_ref!(aux)
                        };
                        let nres_byte = insn_c(call);
                        if a == 61 && nres_byte <= 2 {
                            if let (Value::Table(t), Value::Table(mt)) = (*a0, *a1) {
                                let tbl = self.heap.table(t);
                                if !tbl.readonly && tbl.meta.is_none() {
                                    self.heap.table_mut(t).meta = Some(mt);
                                    let ra = insn_a(call);
                                    set_r!(ra, Value::Table(t));
                                    self.exec.top = if nres_byte == 0 {
                                        base.wrapping_add(usize::from(ra)).wrapping_add(1)
                                    } else {
                                        frame_top
                                    };
                                    pc = call_at.wrapping_add(1);
                                    continue;
                                }
                            }
                        } else if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline2(a, a0, a1, &self.heap)
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.wrapping_add(usize::from(ra)).wrapping_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.wrapping_add(1);
                            continue;
                        }
                        let (val0, val1) = (*a0, *a1);
                        let mut handled = false;
                        if a == 52
                            && nres_byte <= 1
                            && let Value::Table(t) = val0
                            && !self.heap.table(t).readonly
                        {
                            let n = self.heap.table(t).len();
                            if n < self.heap.table(t).array().len() {
                                let _ = self.heap.table_set_array_slot(t, n, val1);
                                self.exec.top = if nres_byte == 0 {
                                    base.wrapping_add(usize::from(insn_a(call)))
                                } else {
                                    frame_top
                                };
                                pc = call_at.wrapping_add(1);
                                if self.heap.total_bytes() >= self.heap.gc.threshold
                                    || self.heap.budget.has_limit()
                                {
                                    sync_pc!();
                                    self.safepoint();
                                    handled = true;
                                } else {
                                    continue;
                                }
                            }
                        }
                        if !handled {
                            let args = [val0, val1, Value::Nil];
                            pc = self
                                .op_fastcall_slow(a, call_at, call, args, 2, base, frame_top, pc);
                        }
                    }
                    op::FASTCALL3 => {
                        let aux = aux!();
                        pc = pc.wrapping_add(1);
                        if !env_is_safe(env_safe) {
                            continue;
                        }
                        let call_at = pc.wrapping_add(usize::from(insn_c(insn))).wrapping_sub(1);
                        let call = code.get(call_at).copied().unwrap_or(0);
                        if insn_op(call) != op::CALL {
                            continue;
                        }
                        let a = insn_a(insn);
                        let a0 = r_ref!(insn_b(insn));
                        let a1 = r_ref!(aux as u8);
                        let a2 = r_ref!((aux >> 8) as u8);
                        let nres_byte = insn_c(call);
                        if nres_byte <= 1
                            && crate::fastcall::try_inline3_write(a, a0, a1, a2, &mut self.heap)
                        {
                            self.exec.top = if nres_byte == 0 {
                                base.wrapping_add(usize::from(insn_a(call)))
                            } else {
                                frame_top
                            };
                            pc = call_at.wrapping_add(1);
                            continue;
                        }
                        if nres_byte <= 2
                            && let Some(val) = crate::fastcall::try_inline3(a, a0, a1, a2)
                        {
                            let ra = insn_a(call);
                            set_r!(ra, val);
                            self.exec.top = if nres_byte == 0 {
                                base.wrapping_add(usize::from(ra)).wrapping_add(1)
                            } else {
                                frame_top
                            };
                            pc = call_at.wrapping_add(1);
                            continue;
                        }
                        let (v0, v1, v2) = (*a0, *a1, *a2);
                        if a == 53 && nres_byte == 0 {
                            let ra = base.wrapping_add(usize::from(insn_a(call)));
                            if let Some(n) = crate::libs::table::fast_unpack3(self, ra, v0, v1, v2)
                            {
                                self.exec.top = ra.wrapping_add(n);
                                pc = call_at.wrapping_add(1);
                            } else {
                                pc = self.op_fastcall_slow(
                                    a,
                                    call_at,
                                    call,
                                    [v0, v1, v2],
                                    3,
                                    base,
                                    frame_top,
                                    pc,
                                );
                            }
                        } else {
                            pc = self.op_fastcall_slow(
                                a,
                                call_at,
                                call,
                                [v0, v1, v2],
                                3,
                                base,
                                frame_top,
                                pc,
                            );
                        }
                    }
                    op::LOADNIL => {
                        set_r!(insn_a(insn), Value::Nil);
                        continue;
                    }
                    op::LOADB => {
                        set_r!(insn_a(insn), Value::Boolean(insn_b(insn) != 0));
                        pc = pc.wrapping_add(usize::from(insn_c(insn)));
                        continue;
                    }
                    op::LOADN => {
                        set_r!(insn_a(insn), Value::Number(f64::from(insn_d(insn))));
                        continue;
                    }
                    op::LOADK => {
                        copy_r!(insn_a(insn), kst_ref!(insn_d(insn)));
                        continue;
                    }
                    op::LOADKX => {
                        let aux = aux!();
                        pc = pc.wrapping_add(1);
                        copy_r!(insn_a(insn), kst_ref!(aux));
                        continue;
                    }
                    op::MOVE => {
                        let v = *r_ref!(insn_b(insn));
                        set_r!(insn_a(insn), v);
                        continue;
                    }
                    op::GETGLOBAL => {
                        let a = insn_a(insn);
                        let insn_pc = pc.wrapping_sub(1);
                        let key = kst_ref!(aux!());
                        let env_id = env_id_of(env_safe);
                        if meta_chain_ok(env_safe)
                            && let &Value::String(key_id) = key
                            && let Some(v) = self
                                .heap
                                .table(env_id)
                                .get_str_cached_ref(key_id, proto.ic.get(insn_pc))
                        {
                            copy_r!(a, v);
                            pc = pc.wrapping_add(1);
                            continue;
                        }
                        let key = *key;
                        pc = pc.wrapping_add(1);
                        if !self.op_getglobal_slow(a, env_id, key, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::SETGLOBAL => {
                        let key = kst!(aux!());
                        pc = pc.wrapping_add(1);
                        if !self.op_setglobal(insn_a(insn), env_id_of(env_safe), key, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::GETUPVAL => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let raw = match self.heap.function(closure) {
                            Function::Lua(c) => c.upvals.get(usize::from(b)).unwrap_or(&NIL),
                            Function::Native(_) => &NIL,
                        };
                        match raw {
                            &Value::UpRef(id) => match *self.heap.upval_ref(id) {
                                Upval::Closed(ref v) => {
                                    copy_r!(a, v);
                                    continue;
                                }
                                Upval::Open(thread, slot) if thread == self.current => {
                                    let v = self.get(slot as usize);
                                    self.set(base.wrapping_add(usize::from(a)), v);
                                }
                                Upval::Open(..) => {
                                    sync_pc!();
                                    let v = self.upval_get(id);
                                    self.set(base.wrapping_add(usize::from(a)), v);
                                }
                            },
                            v => {
                                copy_r!(a, v);
                                continue;
                            }
                        }
                    }
                    op::SETUPVAL => {
                        let v_ref = r_ref!(insn_a(insn));
                        let b = insn_b(insn);
                        let up_id = match self.heap.function(closure) {
                            Function::Lua(c) => match c.upvals.get(usize::from(b)) {
                                Some(&Value::UpRef(id)) => Some(id),
                                _ => None,
                            },
                            Function::Native(_) => None,
                        };
                        if let Some(id) = up_id {
                            let v = *v_ref;
                            match *self.heap.upval_ref(id) {
                                Upval::Closed(_) => {
                                    self.heap.set_upval(id, Upval::Closed(v));
                                    continue;
                                }
                                Upval::Open(thread, slot) if thread == self.current => {
                                    self.set(slot as usize, v);
                                }
                                Upval::Open(..) => {
                                    sync_pc!();
                                    self.upval_set(id, v);
                                }
                            }
                        } else {
                            let collectable = v_ref.is_collectable();
                            let v = *v_ref;
                            if let Function::Lua(c) =
                                self.heap.function_mut_if(closure, collectable)
                                && let Some(slot) = c.upvals.get_mut(usize::from(b))
                            {
                                *slot = v;
                            }
                            continue;
                        }
                    }
                    op::CLOSEUPVALS => {
                        sync_pc!();
                        self.close_upvals(base.wrapping_add(usize::from(insn_a(insn))));
                    }
                    op::GETIMPORT => {
                        let a = insn_a(insn);
                        let kv = kst_ref!(insn_d(insn));
                        if !kv.is_nil() && env_is_safe(env_safe) {
                            copy_r!(a, kv);
                            pc = pc.wrapping_add(1);
                            continue;
                        }
                        let insn_pc = pc.wrapping_sub(1);
                        let env_id = env_id_of(env_safe);
                        let aux = aux!();
                        if meta_chain_ok(env_safe) {
                            let env_tbl = self.heap.table(env_id);
                            let count = aux >> 30;
                            if count == 1
                                && let &Value::String(k0) = kst_ref!(import_key(aux, 0))
                                && let Some(v) =
                                    env_tbl.get_str_cached_ref(k0, proto.ic.get(insn_pc))
                            {
                                copy_r!(a, v);
                                pc = pc.wrapping_add(1);
                                continue;
                            } else if count == 2
                                && let &Value::String(k0) = kst_ref!(import_key(aux, 0))
                                && let Some(&Value::Table(t1)) =
                                    env_tbl.get_str_cached_ref(k0, proto.ic.get(insn_pc))
                                && let &Value::String(k1) = kst_ref!(import_key(aux, 1))
                                && let Some(v) =
                                    self.heap.table(t1).get_str_cached_ref(k1, proto.ic.get(pc))
                            {
                                copy_r!(a, v);
                                pc = pc.wrapping_add(1);
                                continue;
                            }
                        }
                        pc = pc.wrapping_add(1);
                        if !self.op_getimport_slow(a, env_id, &proto.k, aux, base, pc)? {
                            continue 'frame;
                        }
                    }
                    // Tables beside the window (4.4): a raw read that finds a
                    // value (or nil on a table without a metatable), or an
                    // in-place store, directly in the register window.
                    op::GETTABLE => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let c = insn_c(insn);
                        if meta_chain_ok(env_safe)
                            && let &Value::Table(t) = r_ref!(b)
                        {
                            let table = self.heap.table(t);
                            let key = r_ref!(c);
                            if let &Value::Number(n) = key {
                                let i = n as i32;
                                if f64::from(i) == n
                                    && let Some(v) =
                                        table.array().get((i as u32).wrapping_sub(1) as usize)
                                    && (!v.is_nil() || table.meta.is_none())
                                {
                                    copy_r!(a, v);
                                    continue;
                                }
                            }
                            if let Some(v) = table.get_ref(*key) {
                                copy_r!(a, v);
                                continue;
                            }
                            if table.meta.is_none() {
                                set_r!(a, Value::Nil);
                                continue;
                            }
                        }
                        if !self.op_gettable_slow(insn, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::SETTABLE => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let c = insn_c(insn);
                        if meta_chain_ok(env_safe)
                            && let &Value::Table(t) = r_ref!(b)
                        {
                            let v = r_ref!(a);
                            let key = r_ref!(c);
                            if let &Value::Number(n) = key {
                                let i = n as i32;
                                if f64::from(i) == n
                                    && self.heap.table_set_live_array_slot(
                                        t,
                                        (i as u32).wrapping_sub(1) as usize,
                                        v,
                                    )
                                {
                                    continue;
                                }
                            } else if self.heap.table_set_live_slot(t, *key, v) {
                                continue;
                            }
                        }
                        if !self.op_settable_slow(insn, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::GETTABLEKS => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let insn_pc = pc.wrapping_sub(1);
                        let key = kst_ref!(aux!());
                        let mut missed = None;
                        if let &Value::String(key_id) = key {
                            match *r_ref!(b) {
                                Value::Table(t) if meta_chain_ok(env_safe) => {
                                    let table = self.heap.table(t);
                                    if let Some(v) =
                                        table.get_str_cached_ref(key_id, proto.ic.get(insn_pc))
                                    {
                                        copy_r!(a, v);
                                        pc = pc.wrapping_add(1);
                                        continue;
                                    }
                                    match table.meta {
                                        None => {
                                            set_r!(a, Value::Nil);
                                            pc = pc.wrapping_add(1);
                                            continue;
                                        }
                                        Some(cur_mt) if meta_chain_gt1(env_safe) => {
                                            let tm_index = self
                                                .tm_names
                                                .get(Tm::Index as usize)
                                                .copied()
                                                .unwrap_or_default();
                                            let mt_tbl = self.heap.table(cur_mt);
                                            match mt_tbl.get_str_hint(tm_index) {
                                                None => {
                                                    set_r!(a, Value::Nil);
                                                    pc = pc.wrapping_add(1);
                                                    continue;
                                                }
                                                Some(&Value::Table(idx_t)) => {
                                                    let next_tbl = if idx_t == cur_mt {
                                                        mt_tbl
                                                    } else {
                                                        self.heap.table(idx_t)
                                                    };
                                                    if let Some(mv) = next_tbl.get_str_cached_ref(
                                                        key_id,
                                                        proto.ic.get(pc),
                                                    ) {
                                                        copy_r!(a, mv);
                                                        pc = pc.wrapping_add(1);
                                                        continue;
                                                    }
                                                    match next_tbl.meta {
                                                        None => {
                                                            set_r!(a, Value::Nil);
                                                            pc = pc.wrapping_add(1);
                                                            continue;
                                                        }
                                                        Some(next_mt) => {
                                                            if let Some(mv) = index_str_chain_deep(
                                                                &self.heap,
                                                                self.limits.max_meta_chain,
                                                                tm_index,
                                                                next_mt,
                                                                key_id,
                                                                proto.ic.get(pc),
                                                            ) {
                                                                copy_r!(a, mv);
                                                                pc = pc.wrapping_add(1);
                                                                continue;
                                                            }
                                                        }
                                                    }
                                                }
                                                Some(_) => {}
                                            }
                                            missed = Some(t);
                                        }
                                        Some(_) => missed = Some(t),
                                    }
                                }
                                Value::Vector(vec) => {
                                    // C++ GETTABLEKS reads x/y/z (either case)
                                    // before any metatable.
                                    if let Some(x) = vector_component_id(self.vec_keys, vec, key_id)
                                    {
                                        set_r!(a, Value::Number(x));
                                        pc = pc.wrapping_add(1);
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                        }
                        let key = *key;
                        pc = pc.wrapping_add(1);
                        if !self.op_gettableks_slow(host, a, b, key, missed, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::SETTABLEKS => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let insn_pc = pc.wrapping_sub(1);
                        let key = kst_ref!(aux!());
                        if meta_chain_ok(env_safe)
                            && let &Value::Table(t) = r_ref!(b)
                            && let &Value::String(key_id) = key
                            && self.heap.table_set_live_str_slot_cached(
                                t,
                                key_id,
                                r_ref!(a),
                                proto.ic.get(insn_pc),
                            )
                        {
                            pc = pc.wrapping_add(1);
                            continue;
                        }
                        let key = *key;
                        pc = pc.wrapping_add(1);
                        if !self.op_settableks_slow(a, b, key, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::GETTABLEN => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let c = insn_c(insn);
                        if meta_chain_ok(env_safe)
                            && let &Value::Table(t) = r_ref!(b)
                        {
                            let table = self.heap.table(t);
                            let idx = usize::from(c);
                            if let Some(v) = table.array().get(idx) {
                                if !v.is_nil() || table.meta.is_none() {
                                    copy_r!(a, v);
                                    continue;
                                }
                            } else if let Some(v) = table.get_int_ref(i64::from(c).wrapping_add(1))
                            {
                                copy_r!(a, v);
                                continue;
                            } else if table.meta.is_none() {
                                set_r!(a, Value::Nil);
                                continue;
                            }
                        }
                        if !self.op_gettablen_slow(insn, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::SETTABLEN => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let c = insn_c(insn);
                        if meta_chain_ok(env_safe)
                            && let &Value::Table(t) = r_ref!(b)
                            && self
                                .heap
                                .table_set_live_array_slot(t, usize::from(c), r_ref!(a))
                        {
                            continue;
                        }
                        if !self.op_settablen_slow(insn, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::NEWCLOSURE => {
                        pc = self.op_newclosure(
                            insn,
                            &protos,
                            proto,
                            code,
                            closure,
                            env_id_of(env_safe),
                            base,
                            pc,
                        )?;
                    }
                    op::DUPCLOSURE => {
                        let a = insn_a(insn);
                        let env_id = env_id_of(env_safe);
                        let kv = *kst_ref!(insn_d(insn));
                        if let Value::Function(kid) = kv
                            && let Function::Lua(kc) = self.heap.function(kid)
                            && kc.env == env_id
                            && kc.upvals.is_empty()
                        {
                            set_r!(a, Value::Function(kid));
                            continue;
                        }
                        pc = self.op_dupclosure_slow(a, kv, code, closure, env_id, base, pc)?;
                    }
                    op::NAMECALL => {
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let insn_pc = pc.wrapping_sub(1);
                        let kidx = aux!();
                        let key = kst_ref!(kidx);
                        if let &Value::String(key_id) = key {
                            match *r_ref!(b) {
                                Value::Table(t) if meta_chain_ok(env_safe) => {
                                    let table = self.heap.table(t);
                                    let mut v =
                                        table.get_str_cached_ref(key_id, proto.ic.get(insn_pc));
                                    if v.is_none()
                                        && meta_chain_gt1(env_safe)
                                        && let Some(cur_mt) = table.meta
                                    {
                                        let tm_index = self
                                            .tm_names
                                            .get(Tm::Index as usize)
                                            .copied()
                                            .unwrap_or_default();
                                        let mt_tbl = self.heap.table(cur_mt);
                                        if let Some(&Value::Table(idx_t)) =
                                            mt_tbl.get_str_hint(tm_index)
                                        {
                                            let next_tbl = if idx_t == cur_mt {
                                                mt_tbl
                                            } else {
                                                self.heap.table(idx_t)
                                            };
                                            v = next_tbl
                                                .get_str_cached_ref(key_id, proto.ic.get(pc));
                                            if v.is_none()
                                                && let Some(next_mt) = next_tbl.meta
                                                && let Some(mv) = index_str_chain_deep(
                                                    &self.heap,
                                                    self.limits.max_meta_chain,
                                                    tm_index,
                                                    next_mt,
                                                    key_id,
                                                    proto.ic.get(pc),
                                                )
                                                && !mv.is_nil()
                                            {
                                                v = Some(mv);
                                            }
                                        }
                                    }
                                    if let Some(v) = v {
                                        set_r!(a.wrapping_add(1), Value::Table(t));
                                        copy_r!(a, v);
                                        pc = pc.wrapping_add(1);
                                        continue;
                                    }
                                }
                                Value::String(s) if meta_chain_gt1(env_safe) => {
                                    if let Some(mt) = self.string_meta {
                                        let mt_tbl = self.heap.table(mt);
                                        let tm_namecall = self
                                            .tm_names
                                            .get(Tm::NameCall as usize)
                                            .copied()
                                            .unwrap_or_default();
                                        let tm_index = self
                                            .tm_names
                                            .get(Tm::Index as usize)
                                            .copied()
                                            .unwrap_or_default();
                                        if mt_tbl
                                            .get_tm_cached(tm_namecall, TM_FLAG_NAMECALL)
                                            .is_nil()
                                            && let Some(&Value::Table(str_lib)) =
                                                mt_tbl.get_str_hint(tm_index)
                                            && let Some(v) = self
                                                .heap
                                                .table(str_lib)
                                                .get_str_cached_ref(key_id, proto.ic.get(pc))
                                        {
                                            set_r!(a.wrapping_add(1), Value::String(s));
                                            copy_r!(a, v);
                                            pc = pc.wrapping_add(1);
                                            continue;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        let key = *key;
                        pc = pc.wrapping_add(1);
                        if !self.op_namecall_slow(a, b, kidx, key, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::CALL | op::CALLFB => {
                        let a = insn_a(insn);
                        let callee_value = *r_ref!(a);
                        if self.interrupt_on {
                            self.interrupt_at(host, pc)?;
                            regs = window!();
                        }
                        if insn_op(insn) == op::CALLFB {
                            pc = pc.wrapping_add(1);
                        }
                        let b = insn_b(insn);
                        let c = insn_c(insn);
                        let callee = base.wrapping_add(usize::from(a));
                        let nresults = i32::from(c).wrapping_sub(1);
                        let nargs = if b == 0 {
                            self.exec.top.saturating_sub(callee.wrapping_add(1))
                        } else {
                            usize::from(b).wrapping_sub(1)
                        };
                        let mut handled = false;
                        if let Value::Function(id) = callee_value {
                            let lua_call = if id == closure {
                                let pid = self
                                    .exec
                                    .frames
                                    .last()
                                    .map_or(crate::value::ProtoId::default(), Frame::lua_proto);
                                Some((pid, env_id_of(env_safe), proto, true))
                            } else if let Function::Lua(lua) = self.heap.function(id) {
                                Some((lua.proto_id, lua.env, protos.get(lua.proto_id), false))
                            } else {
                                None
                            };
                            if let Some((proto_id, callee_env, callee_proto, is_self)) = lua_call {
                                let same_env = is_self
                                    || (callee_env == env_id_of(env_safe) && !self.env_changed);
                                let frame = if !callee_proto.is_vararg {
                                    self.enter_lua_fixed(
                                        callee,
                                        (id, proto_id),
                                        callee_proto,
                                        nargs,
                                        nresults,
                                        pc,
                                        same_env,
                                        true,
                                    )?
                                } else {
                                    self.enter_lua_vararg(
                                        callee,
                                        (id, proto_id),
                                        callee_proto,
                                        nargs,
                                        nresults,
                                        pc,
                                        same_env,
                                    )?
                                };
                                if is_self {
                                    base = frame.base();
                                    frame_top = frame.top();
                                    pc = 0;
                                } else if same_env {
                                    proto = callee_proto;
                                    closure = frame.closure;
                                    base = frame.base();
                                    frame_top = frame.top();
                                    pc = 0;
                                    code = &callee_proto.code;
                                } else {
                                    switch_to!(frame, callee_proto, callee_env, 0);
                                }
                                handled = true;
                            } else if let Function::Native(native) = self.heap.function(id) {
                                let func = native.func;
                                match func {
                                    NativeFn::Plain(_)
                                    | NativeFn::MathRandom(_)
                                    | NativeFn::Interruptible(_)
                                    | NativeFn::HostPlain(..) => {
                                        if matches!(func, NativeFn::MathRandom(_))
                                            && c <= 2
                                            && self.exec.frames.len().saturating_add(1)
                                                < self.limits.max_calls
                                            && {
                                                let need = callee
                                                    .saturating_add(1)
                                                    .saturating_add(nargs)
                                                    .saturating_add(MIN_STACK);
                                                need <= base.saturating_add(WINDOW)
                                                    && need <= self.limits.max_stack_slots
                                            }
                                            && let Some(r) = crate::libs::math::random_fast(
                                                &mut self.rng_state,
                                                regs,
                                                a,
                                                nargs,
                                            )
                                        {
                                            if c != 1 {
                                                set_r!(a, Value::Number(r));
                                            }
                                            self.exec.top = if c == 0 {
                                                callee.wrapping_add(1)
                                            } else {
                                                frame_top
                                            };
                                            continue;
                                        }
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
                                        refresh_env!();
                                        handled = true;
                                    }
                                    NativeFn::Format(_) => {
                                        handled = self
                                            .call_format_fast(callee, nargs, nresults, frame_top);
                                    }
                                    NativeFn::TableFind(_)
                                        if c <= 2
                                            && self.exec.frames.len().saturating_add(1)
                                                < self.limits.max_calls
                                            && {
                                                let need = callee
                                                    .saturating_add(1)
                                                    .saturating_add(nargs)
                                                    .saturating_add(MIN_STACK);
                                                need <= base.saturating_add(WINDOW)
                                                    && need <= self.limits.max_stack_slots
                                            } =>
                                    {
                                        if let Some(res) = crate::libs::table::find_fast(
                                            &self.heap, regs, a, nargs,
                                        ) {
                                            if c != 1 {
                                                set_r!(a, res);
                                            }
                                            self.exec.top = if c == 0 {
                                                callee.wrapping_add(1)
                                            } else {
                                                frame_top
                                            };
                                            if self.heap.total_bytes() >= self.heap.gc.threshold
                                                || self.heap.budget.has_limit()
                                            {
                                                sync_pc!();
                                                self.safepoint();
                                                handled = true;
                                            } else {
                                                continue;
                                            }
                                        }
                                    }
                                    NativeFn::Pcall(_) | NativeFn::Xpcall(_) => {
                                        let is_xpcall = matches!(func, NativeFn::Xpcall(_));
                                        let min_args = if is_xpcall { 2 } else { 1 };
                                        if nargs >= min_args
                                            && let Value::Function(f) =
                                                self.get(callee.wrapping_add(1))
                                            && let Function::Lua(lua) = self.heap.function(f)
                                        {
                                            let handler = if is_xpcall {
                                                let h = self.get(callee.wrapping_add(2));
                                                if matches!(h, Value::Function(_)) {
                                                    Some(h)
                                                } else {
                                                    None
                                                }
                                            } else {
                                                None
                                            };
                                            if !is_xpcall || handler.is_some() {
                                                let proto_id = lua.proto_id;
                                                let callee_env = lua.env;
                                                let callee_proto = protos.get(proto_id);
                                                let frame = self.enter_protected(
                                                    (callee, id, nargs, nresults),
                                                    (f, proto_id),
                                                    callee_proto,
                                                    handler,
                                                    pc,
                                                )?;
                                                switch_to!(frame, callee_proto, callee_env, 0);
                                                handled = true;
                                            }
                                        }
                                    }
                                    NativeFn::CoResume(_)
                                    | NativeFn::CoWrap(_)
                                    | NativeFn::CoYield(_) => {
                                        let switched = match func {
                                            NativeFn::CoYield(_) => self
                                                .enter_co_yield((callee, id, nargs, nresults), pc),
                                            _ => self.enter_co_resume(
                                                (callee, id, nargs, nresults),
                                                pc,
                                                matches!(func, NativeFn::CoWrap(_)),
                                            ),
                                        };
                                        if let Some((frame, next_pc)) = switched {
                                            let next_env = self.closure_env(frame.closure);
                                            switch_to!(
                                                frame,
                                                protos.get(frame.lua_proto()),
                                                next_env,
                                                next_pc
                                            );
                                            handled = true;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if !handled {
                            match self.op_call_slow(
                                host, &protos, callee, nargs, nresults, frame_top, pc,
                            )? {
                                CallSlow::SameFrame => refresh_env!(),
                                CallSlow::SwitchLua(frame, env, next_pc) => {
                                    switch_to!(frame, protos.get(frame.lua_proto()), env, next_pc);
                                    env_safe =
                                        update_env(env_safe, env, self.heap.table(env).safeenv);
                                }
                                CallSlow::ReenterFrame => continue 'frame,
                                CallSlow::Exit(exit) => return Ok(exit),
                            }
                        }
                    }
                    op::RETURN => {
                        if self.interrupt_on {
                            self.interrupt_at(host, pc)?;
                        }
                        let a = insn_a(insn);
                        let b = insn_b(insn);
                        let ra = base.wrapping_add(usize::from(a));
                        let n = if b == 0 {
                            self.exec.top.saturating_sub(ra)
                        } else {
                            usize::from(b).wrapping_sub(1)
                        };
                        self.close_upvals(base);
                        if let Some((done, caller)) = self.exec.frames.pop_plain() {
                            let nresults = done.nresults();
                            if nresults == 1 {
                                let src = if n >= 1 {
                                    self.exec.stack.get(ra).unwrap_or(&NIL)
                                } else {
                                    &NIL
                                };
                                let v = *src;
                                if let Some(slot) = self.exec.stack.get_mut(done.func()) {
                                    *slot = v;
                                }
                                self.exec.top = caller.top();
                            } else if nresults == 0 {
                                self.exec.top = caller.top();
                            } else {
                                self.return_plain(done, caller, ra, n);
                            }
                            if caller.closure == closure {
                                base = caller.base();
                                frame_top = caller.top();
                                pc = caller.savedpc();
                            } else if done.has(Frame::SAME_ENV) && !self.env_changed {
                                proto = protos.get(caller.lua_proto());
                                closure = caller.closure;
                                base = caller.base();
                                frame_top = caller.top();
                                pc = caller.savedpc();
                                code = &proto.code;
                            } else {
                                let caller_env = self.closure_env(caller.closure);
                                switch_to!(
                                    caller,
                                    protos.get(caller.lua_proto()),
                                    caller_env,
                                    caller.savedpc()
                                );
                            }
                        } else {
                            match self.op_return_slow(ra, n, pc)? {
                                CallSlow::SwitchLua(caller, caller_env, next_pc) => {
                                    switch_to!(
                                        caller,
                                        protos.get(caller.lua_proto()),
                                        caller_env,
                                        next_pc
                                    );
                                    env_safe = update_env(
                                        env_safe,
                                        caller_env,
                                        self.heap.table(caller_env).safeenv,
                                    );
                                }
                                CallSlow::Exit(exit) => return Ok(exit),
                                CallSlow::SameFrame | CallSlow::ReenterFrame => continue 'frame,
                            }
                        }
                    }
                    op::JUMP => jump_checked_continue!(insn_d(insn)),
                    op::JUMPBACK => {
                        if self.interrupt_on {
                            self.interrupt_at(host, pc)?;
                            pc = jump(pc, insn_d(insn));
                        } else {
                            pc = jump(pc, insn_d(insn));
                            continue;
                        }
                    }
                    op::JUMPX => {
                        if self.interrupt_on {
                            self.interrupt_at(host, pc)?;
                            pc = jump(pc, insn_e(insn));
                        } else {
                            pc = jump(pc, insn_e(insn));
                            continue;
                        }
                    }
                    op::JUMPIF => {
                        if r_ref!(insn_a(insn)).truthy() {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            continue;
                        }
                    }
                    op::JUMPIFNOT => {
                        if !r_ref!(insn_a(insn)).truthy() {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            continue;
                        }
                    }
                    o @ (op::JUMPIFEQ | op::JUMPIFNOTEQ) => {
                        let aux = aux!();
                        let (ra, rb) = (r_ref!(insn_a(insn)), r_ref!(aux as u8));
                        let want = o == op::JUMPIFEQ;
                        let result = match (ra, rb) {
                            (&Value::Number(x), &Value::Number(y)) => Some(x == y),
                            (&Value::String(x), &Value::String(y)) => Some(x.index == y.index),
                            (&Value::Table(_), &Value::Table(_))
                            | (&Value::Userdata(_), &Value::Userdata(_)) => None,
                            (&Value::Integer(x), &Value::Integer(y)) => Some(x == y),
                            _ => Some(ra.same_type(*rb) && ra.raw_eq(*rb)),
                        };
                        if let Some(result) = result {
                            if result == want {
                                jump_checked_continue!(insn_d(insn));
                            } else {
                                pc = pc.wrapping_add(1);
                                continue;
                            }
                        } else {
                            compare_tail!(insn, aux);
                        }
                    }
                    o @ (op::JUMPIFLE | op::JUMPIFNOTLE) => {
                        let aux = aux!();
                        let (ra, rb) = (r_ref!(insn_a(insn)), r_ref!(aux as u8));
                        let want = o == op::JUMPIFLE;
                        match (ra, rb) {
                            (&Value::Number(x), &Value::Number(y)) => {
                                if (x <= y) == want {
                                    jump_checked_continue!(insn_d(insn));
                                } else {
                                    pc = pc.wrapping_add(1);
                                    continue;
                                }
                            }
                            (&Value::String(x), &Value::String(y)) => {
                                let le = x.index == y.index
                                    || self.heap.str_bytes(x) <= self.heap.str_bytes(y);
                                if le == want {
                                    jump_checked_continue!(insn_d(insn));
                                } else {
                                    pc = pc.wrapping_add(1);
                                    continue;
                                }
                            }
                            _ => compare_tail!(insn, aux),
                        }
                    }
                    o @ (op::JUMPIFLT | op::JUMPIFNOTLT) => {
                        let aux = aux!();
                        let (ra, rb) = (r_ref!(insn_a(insn)), r_ref!(aux as u8));
                        let want = o == op::JUMPIFLT;
                        match (ra, rb) {
                            (&Value::Number(x), &Value::Number(y)) => {
                                if (x < y) == want {
                                    jump_checked_continue!(insn_d(insn));
                                } else {
                                    pc = pc.wrapping_add(1);
                                    continue;
                                }
                            }
                            (&Value::String(x), &Value::String(y)) => {
                                let lt = x.index != y.index
                                    && self.heap.str_bytes(x) < self.heap.str_bytes(y);
                                if lt == want {
                                    jump_checked_continue!(insn_d(insn));
                                } else {
                                    pc = pc.wrapping_add(1);
                                    continue;
                                }
                            }
                            _ => compare_tail!(insn, aux),
                        }
                    }
                    op::ADD => {
                        arith_vv!(insn, insn_a(insn), +, r_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                    }
                    op::SUB => {
                        arith_vv!(insn, insn_a(insn), -, r_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                    }
                    op::MUL => {
                        arith_vvn!(insn, insn_a(insn), *, r_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                    }
                    op::DIV => {
                        arith_vvn!(insn, insn_a(insn), /, r_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                    }
                    op::MOD => arith_mod!(
                        insn,
                        insn_a(insn),
                        r_ref!(insn_b(insn)),
                        r_ref!(insn_c(insn))
                    ),
                    op::POW => {
                        if let (&Value::Number(p), &Value::Number(q)) =
                            (r_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                        {
                            set_r!(insn_a(insn), Value::Number(powf_ool(p, q)));
                            continue;
                        }
                        sync_pc!();
                        if !self.arith_tail(insn, &proto.k, pc)? {
                            continue 'frame;
                        }
                    }
                    op::IDIV => arith_idiv!(
                        insn,
                        insn_a(insn),
                        r_ref!(insn_b(insn)),
                        r_ref!(insn_c(insn))
                    ),
                    op::ADDK => {
                        arith_vv!(insn, insn_a(insn), +, r_ref!(insn_b(insn)), kst_ref!(insn_c(insn)))
                    }
                    op::SUBK => {
                        arith_vv!(insn, insn_a(insn), -, r_ref!(insn_b(insn)), kst_ref!(insn_c(insn)))
                    }
                    op::MULK => {
                        arith_vvn!(insn, insn_a(insn), *, r_ref!(insn_b(insn)), kst_ref!(insn_c(insn)))
                    }
                    op::DIVK => {
                        arith_vvn!(insn, insn_a(insn), /, r_ref!(insn_b(insn)), kst_ref!(insn_c(insn)))
                    }
                    op::MODK => arith_mod!(
                        insn,
                        insn_a(insn),
                        r_ref!(insn_b(insn)),
                        kst_ref!(insn_c(insn))
                    ),
                    op::IDIVK => arith_idiv!(
                        insn,
                        insn_a(insn),
                        r_ref!(insn_b(insn)),
                        kst_ref!(insn_c(insn))
                    ),
                    op::POWK => {
                        if let (&Value::Number(nb), &Value::Number(nk)) =
                            (r_ref!(insn_b(insn)), kst_ref!(insn_c(insn)))
                        {
                            let v = if nk == 2.0 {
                                nb * nb
                            } else if nk == 0.5 {
                                nb.sqrt()
                            } else if nk == 3.0 {
                                nb * nb * nb
                            } else {
                                powf_ool(nb, nk)
                            };
                            set_r!(insn_a(insn), Value::Number(v));
                            continue;
                        }
                        sync_pc!();
                        if !self.arith_tail(insn, &proto.k, pc)? {
                            continue 'frame;
                        }
                    }
                    op::SUBRK => {
                        arith_vv!(insn, insn_a(insn), -, kst_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                    }
                    op::DIVRK => {
                        arith_vvn!(insn, insn_a(insn), /, kst_ref!(insn_b(insn)), r_ref!(insn_c(insn)))
                    }
                    op::AND => {
                        let b = insn_b(insn);
                        let out = if r_ref!(b).truthy() {
                            *r_ref!(insn_c(insn))
                        } else {
                            *r_ref!(b)
                        };
                        set_r!(insn_a(insn), out);
                        continue;
                    }
                    op::OR => {
                        let b = insn_b(insn);
                        let out = if r_ref!(b).truthy() {
                            *r_ref!(b)
                        } else {
                            *r_ref!(insn_c(insn))
                        };
                        set_r!(insn_a(insn), out);
                        continue;
                    }
                    op::ANDK => {
                        let b = insn_b(insn);
                        if r_ref!(b).truthy() {
                            copy_r!(insn_a(insn), kst_ref!(insn_c(insn)));
                        } else {
                            let out = *r_ref!(b);
                            set_r!(insn_a(insn), out);
                        }
                        continue;
                    }
                    op::ORK => {
                        let b = insn_b(insn);
                        if r_ref!(b).truthy() {
                            let out = *r_ref!(b);
                            set_r!(insn_a(insn), out);
                        } else {
                            copy_r!(insn_a(insn), kst_ref!(insn_c(insn)));
                        }
                        continue;
                    }
                    op::CONCAT => {
                        if !self.op_concat(insn, base, pc)? {
                            continue 'frame;
                        }
                    }
                    op::NOT => {
                        let res = !r_ref!(insn_b(insn)).truthy();
                        set_r!(insn_a(insn), Value::Boolean(res));
                        continue;
                    }
                    op::MINUS => {
                        match *r_ref!(insn_b(insn)) {
                            Value::Number(n) => {
                                set_r!(insn_a(insn), Value::Number(-n));
                                continue;
                            }
                            Value::Vector([x, y, z]) => {
                                set_r!(insn_a(insn), Value::Vector([-x, -y, -z]));
                                continue;
                            }
                            _ => {}
                        }
                        sync_pc!();
                        if !self.arith_tail(insn, &proto.k, pc)? {
                            continue 'frame;
                        }
                    }
                    op::LENGTH => {
                        let a = insn_a(insn);
                        let x = *r_ref!(insn_b(insn));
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
                        let aux = aux!();
                        pc = pc.wrapping_add(1);
                        self.op_newtable(insn, aux, base, pc)?;
                    }
                    op::DUPTABLE => {
                        self.op_duptable(insn_a(insn), kst!(insn_d(insn)), base, pc)?;
                    }
                    op::SETLIST => {
                        let aux = aux!();
                        pc = pc.wrapping_add(1);
                        self.op_setlist(insn, aux, base, frame_top, pc)?;
                    }
                    op::FORNPREP => {
                        let a = insn_a(insn);
                        if !(matches!(r_ref!(a), Value::Number(_))
                            && matches!(r_ref!(a.wrapping_add(1)), Value::Number(_))
                            && matches!(r_ref!(a.wrapping_add(2)), Value::Number(_)))
                        {
                            sync_pc!();
                            self.fornprep_tail(a)?;
                            regs = window!();
                        }
                        let limit = number_ref(r_ref!(a));
                        let step = number_ref(r_ref!(a.wrapping_add(1)));
                        let idx = number_ref(r_ref!(a.wrapping_add(2)));
                        let run = if step > 0.0 {
                            idx <= limit
                        } else {
                            limit <= idx
                        };
                        if !run {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            continue;
                        }
                    }
                    op::FORNLOOP => {
                        if self.interrupt_on {
                            self.interrupt_at(host, pc)?;
                            regs = window!();
                        }
                        let a = insn_a(insn);
                        if let Some(
                            [
                                Value::Number(limit),
                                Value::Number(step),
                                Value::Number(idx_slot),
                            ],
                        ) = regs
                            .get_mut(usize::from(a)..)
                            .and_then(|s| s.first_chunk_mut::<3>())
                        {
                            let step = *step;
                            let limit = *limit;
                            let idx = *idx_slot + step;
                            *idx_slot = idx;
                            if if step > 0.0 {
                                idx <= limit
                            } else {
                                limit <= idx
                            } {
                                pc = jump(pc, insn_d(insn));
                            }
                            continue;
                        }
                        pc = self.fornloop_fallback(a, insn_d(insn), base, pc);
                    }
                    op::FORGPREP => {
                        let Some(next_pc) = self.op_forgprep(host, insn, base, frame_top, pc)?
                        else {
                            continue 'frame;
                        };
                        pc = next_pc;
                    }
                    op::FORGLOOP => {
                        if self.interrupt_on {
                            self.interrupt_at(host, pc)?;
                            regs = window!();
                        }
                        let a = insn_a(insn);
                        let aux = aux!();
                        if let (&Value::Nil, &Value::Table(t)) =
                            (r_ref!(a), r_ref!(a.wrapping_add(1)))
                        {
                            let index = match *r_ref!(a.wrapping_add(2)) {
                                Value::LightUserdata(p, _) => {
                                    usize::try_from(p).unwrap_or(usize::MAX)
                                }
                                _ => 0,
                            };
                            let nvars = (aux & 0xff) as usize;
                            if nvars > 2 && (aux as i32) >= 0 {
                                for i in 2..nvars {
                                    set_r!(a.wrapping_add(3).wrapping_add(i as u8), Value::Nil);
                                }
                            }
                            let table = self.heap.table(t);
                            let arr = table.array();
                            if let Some(value) = arr.get(index)
                                && !value.is_nil()
                            {
                                let next = index.wrapping_add(1);
                                set_r!(
                                    a.wrapping_add(2),
                                    Value::LightUserdata(next as u64, LU_TAG_ITERATOR)
                                );
                                set_r!(a.wrapping_add(3), Value::Number(next as f64));
                                if nvars >= 2 {
                                    copy_r!(a.wrapping_add(4), value);
                                }
                                pc = jump(pc, insn_d(insn));
                                continue;
                            }
                            if (aux as i32) < 0 {
                                pc = pc.wrapping_add(1);
                                continue;
                            }
                            if index >= arr.len()
                                && let Some(node) = table.nodes().get(index.wrapping_sub(arr.len()))
                                && !node.val.is_nil()
                            {
                                let next = index.wrapping_add(1);
                                set_r!(
                                    a.wrapping_add(2),
                                    Value::LightUserdata(next as u64, LU_TAG_ITERATOR)
                                );
                                copy_r!(a.wrapping_add(3), &node.key);
                                if nvars >= 2 {
                                    copy_r!(a.wrapping_add(4), &node.val);
                                }
                                pc = jump(pc, insn_d(insn));
                                continue;
                            }
                            match table.next_from_slow(index) {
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
                                None => pc = pc.wrapping_add(1),
                            }
                            continue;
                        }
                        self.op_forgloop_slow(insn, aux, base, frame_top, pc)?;
                        continue 'frame;
                    }
                    o @ (op::FORGPREP_INEXT | op::FORGPREP_NEXT) => {
                        let a = insn_a(insn);
                        let builtin = env_is_safe(env_safe)
                            && matches!(r_ref!(a.wrapping_add(1)), Value::Table(_))
                            && if o == op::FORGPREP_INEXT {
                                matches!(r_ref!(a.wrapping_add(2)), &Value::Number(n) if n == 0.0)
                            } else {
                                r_ref!(a.wrapping_add(2)).is_nil()
                            };
                        if builtin {
                            set_r!(a, Value::Nil);
                            set_r!(a.wrapping_add(2), Value::LightUserdata(0, LU_TAG_ITERATOR));
                            jump_checked_continue!(insn_d(insn));
                        } else if matches!(r_ref!(a), Value::Function(_)) {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            sync_pc!();
                            let v = self.get(base.wrapping_add(usize::from(a)));
                            return Err(self.type_error(v, "iterate over"));
                        }
                    }
                    op::GETVARARGS => {
                        self.op_getvarargs(insn, proto.numparams, base, pc)?;
                    }
                    op::JUMPXEQKNIL => {
                        let aux = aux!();
                        let hit = r_ref!(insn_a(insn)).is_nil();
                        if hit != (aux >> 31 != 0) {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            pc = pc.wrapping_add(1);
                            continue;
                        }
                    }
                    op::JUMPXEQKB => {
                        let aux = aux!();
                        let hit = matches!(r_ref!(insn_a(insn)), &Value::Boolean(v) if v == (aux & 1 != 0));
                        if hit != (aux >> 31 != 0) {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            pc = pc.wrapping_add(1);
                            continue;
                        }
                    }
                    op::JUMPXEQKN => {
                        let aux = aux!();
                        let kv = kst_ref!(aux & 0x00ff_ffff);
                        let hit = matches!(
                            (r_ref!(insn_a(insn)), kv),
                            (&Value::Number(x), &Value::Number(y)) if x == y
                        );
                        if hit != (aux >> 31 != 0) {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            pc = pc.wrapping_add(1);
                            continue;
                        }
                    }
                    op::JUMPXEQKS => {
                        let aux = aux!();
                        let kv = kst_ref!(aux & 0x00ff_ffff);
                        let hit = matches!(
                            (r_ref!(insn_a(insn)), kv),
                            (&Value::String(x), &Value::String(y)) if x == y
                        );
                        if hit != (aux >> 31 != 0) {
                            jump_checked_continue!(insn_d(insn));
                        } else {
                            pc = pc.wrapping_add(1);
                            continue;
                        }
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
