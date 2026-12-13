//! The table library (C++ `ltablib.cpp`), every function upstream
//! registers, and the fast bodies of `table.insert` and `unpack`
//! (`fastcall.rs`).

use crate::call::{CallMode, Outcome, Resume};
use crate::error::VmResult;
use crate::hosted::Dispatch;
use crate::libs::append;
use crate::meta::{Meta, Post};
use crate::native::{Args, interruptible, plain, resumable};
use crate::table::{MAXSIZE, TableError};
use crate::value::{TableId, Value};
use crate::vm::{Core, MIN_STACK, Tm};

pub(crate) fn open(vm: &mut Core) -> VmResult<()> {
    let t = vm.open_lib(
        "table",
        // C++ `tab_funcs` order (docs/luau-safe-vm-pairs-order.md, 3.3
        // item 8).
        &[
            ("concat", interruptible(concat)),
            ("foreach", resumable(foreach)),
            ("foreachi", resumable(foreachi)),
            ("getn", plain(getn)),
            ("maxn", plain(maxn)),
            ("insert", plain(insert)),
            ("remove", plain(remove)),
            ("sort", resumable(crate::libs::sort::sort)),
            ("pack", plain(pack)),
            ("unpack", plain(unpack)),
            ("move", interruptible(tmove)),
            ("create", plain(create)),
            ("find", resumable(find)),
            ("clear", plain(clear)),
            ("freeze", plain(freeze)),
            ("isfrozen", plain(isfrozen)),
            ("clone", plain(clone)),
        ],
    )?;
    // Lua 5.1 compatibility: the global `unpack` is `table.unpack`.
    let name = vm.heap.intern(b"unpack")?;
    let unpack = vm.heap.table(t).get_str(name);
    let globals = vm.exec.globals;
    vm.raw_set_str(globals, "unpack", unpack)
}

fn len_of(vm: &Core, t: TableId) -> i32 {
    i32::try_from(vm.heap.table(t).len()).unwrap_or(i32::MAX)
}

/// C++ `lua_rawseti`, with its read-only check.
fn rawseti(vm: &mut Core, t: TableId, i: i32, v: Value) -> VmResult<()> {
    if vm.heap.table(t).readonly {
        return Err(vm.runtime_error("attempt to modify a readonly table"));
    }
    vm.raw_set(t, Value::Number(f64::from(i)), v)
}

fn pack(vm: &mut Core, args: Args) -> VmResult<usize> {
    let n = args.nargs;
    let t = vm.new_table(n, 1)?;
    for i in 0..n {
        let v = vm.get(args.base.saturating_add(i));
        if let Some(slot) = vm.heap.table_mut(t).array_mut().get_mut(i) {
            *slot = v;
        }
    }
    vm.raw_set_str(t, "n", Value::Number(n as f64))?;
    vm.ret(&[Value::Table(t)])
}

fn unpack(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let i = vm.opt_integer(args, 2, 1)?;
    let default_end = len_of(vm, t);
    let e = vm.opt_integer(args, 3, default_end)?;
    if i > e {
        return Ok(0);
    }
    // The element count minus one, guarded before adding one (C++).
    let n = (e as u32).wrapping_sub(i as u32);
    let n = usize::try_from(n).unwrap_or(usize::MAX);
    if n >= i32::MAX as usize || !vm.check_stack(args, n.saturating_add(1)) {
        return Err(vm.lib_error("too many results to unpack"));
    }
    let n = n.saturating_add(1);
    let mut k = i;
    for _ in 0..n {
        let v = vm.heap.table(t).get_int(i64::from(k));
        vm.push(v)?;
        k = k.wrapping_add(1);
    }
    Ok(n)
}

/// `luauF_tunpack`: all results wanted, and either the whole table
/// (`unpack(t)`) or `unpack(t, 1, n)`, when the `n` values are all in the
/// array part and fit the stack.
pub(crate) fn fast_unpack(
    vm: &mut Core,
    ra: usize,
    nresults: i32,
    [a0, a1, a2]: [Value; 3],
    nparams: usize,
) -> Option<usize> {
    let Value::Table(t) = a0 else { return None };
    if nparams < 1 || nresults >= 0 {
        return None;
    }
    let n = if nparams == 1 {
        len_of(vm, t)
    } else if let (3, Value::Number(i), Value::Number(e)) = (nparams, a1, a2)
        && i == 1.0
    {
        e as i32
    } else {
        return None;
    };
    let n = usize::try_from(n).ok()?;
    let table = vm.heap.table(t);
    let values = table.array().get(..n)?;
    // The library function needs `top + n + 1` slots (`check_stack`, with
    // its arguments at `ra + 1 ..`) within `Limits::max_stack_slots`; a
    // thread's stack can start above that limit, so its length alone does
    // not say. Fall back unless the call would succeed too.
    let needed = ra
        .saturating_add(nparams)
        .saturating_add(n)
        .saturating_add(2);
    if ra.saturating_add(n) > vm.exec.stack.len()
        || needed > vm.limits.max_stack_slots
        || n.saturating_add(nparams) > crate::libs::LUAI_MAXCSTACK
    {
        return None;
    }
    let dst = vm.exec.stack.get_mut(ra..ra.saturating_add(n))?;
    dst.copy_from_slice(values);
    Some(n)
}

fn concat(vm: &mut Core, host: &mut dyn Dispatch, args: Args) -> VmResult<usize> {
    let sep = match vm.opt_string(args, 2)? {
        Some(id) => vm.heap.str_bytes(id).to_vec(),
        None => Vec::new(),
    };
    let t = vm.check_table(args, 1)?;
    let i = vm.opt_integer(args, 3, 1)?;
    let default_last = len_of(vm, t);
    let last = vm.opt_integer(args, 4, default_last)?;
    let mut out = Vec::new();
    let mut num_buf = [0u8; 32];
    let mut k = i;
    let mut steps = 0u32;
    while k <= last {
        steps = steps.wrapping_add(1);
        if vm.interrupt_on && (steps & 1023) == 0 {
            vm.interrupt(host)?;
        }
        let v = vm.heap.table(t).get_int(i64::from(k));
        match v {
            Value::String(id) => append(vm, &mut out, vm.heap.str_bytes(id))?,
            Value::Number(n) => {
                append(vm, &mut out, crate::num::format_num_bytes(n, &mut num_buf))?;
            }
            other => {
                let tn = vm.obj_type_name(other);
                return Err(vm.lib_error(format!(
                    "invalid value ({tn}) at index {k} in table for 'concat'"
                )));
            }
        }
        if k == last {
            break;
        }
        append(vm, &mut out, &sep)?;
        k = k.saturating_add(1);
    }
    vm.ret_str(&out)
}

/// C++ `moveelements` within one table: `t[f..=e]` to `t[to..]`.
fn move_elements(vm: &mut Core, t: TableId, f: i32, e: i32, to: i32) -> VmResult<()> {
    if vm.heap.table(t).readonly {
        return Err(vm.runtime_error("attempt to modify a readonly table"));
    }
    if f > e {
        return Ok(());
    }
    let f = i64::from(f);
    let mut e = i64::from(e);
    let to = i64::from(to);
    // When shifting right for `table.insert`, the highest destination slot may
    // sit at `array.len() + 1` and trigger C++'s `sizearray + 1` geometric
    // rehash. Write that boundary element first so the remaining range fits in
    // the grown array and shifts in one `copy_within`.
    if to > f && f >= 1 && to >= 1 {
        let len = e.saturating_sub(f).saturating_add(1);
        let dst_end = to.saturating_add(len).saturating_sub(1);
        let arr_len = vm.heap.table(t).array().len() as i64;
        if dst_end == arr_len.saturating_add(1) {
            let v = vm.heap.table(t).get_int(e);
            vm.raw_set(t, Value::Number(dst_end as f64), v)?;
            if e == f {
                return Ok(());
            }
            e = e.saturating_sub(1);
        }
    }
    if f >= 1 && to >= 1 {
        let len = e.saturating_sub(f).saturating_add(1);
        let arr_len = vm.heap.table(t).array().len() as i64;
        if e <= arr_len && to.saturating_add(len).saturating_sub(1) <= arr_len {
            let src_start = usize::try_from(f.saturating_sub(1)).unwrap_or(0);
            let dst_start = usize::try_from(to.saturating_sub(1)).unwrap_or(0);
            let n = usize::try_from(len).unwrap_or(0);
            if vm
                .heap
                .copy_table_array_slice(t, src_start, t, dst_start, n)
            {
                return Ok(());
            }
        }
    }
    let count = e.saturating_sub(f);
    if to > f {
        for k in (0..=count).rev() {
            let v = vm.heap.table(t).get_int(f.saturating_add(k));
            vm.raw_set(t, Value::Number(to.saturating_add(k) as f64), v)?;
        }
    } else {
        for k in 0..=count {
            let v = vm.heap.table(t).get_int(f.saturating_add(k));
            vm.raw_set(t, Value::Number(to.saturating_add(k) as f64), v)?;
        }
    }
    Ok(())
}

fn insert(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let n = len_of(vm, t);
    let pos = match args.nargs {
        2 => n.saturating_add(1),
        3 => {
            let pos = vm.check_integer(args, 2)?;
            if 1 <= pos && pos <= n {
                move_elements(vm, t, pos, n, pos.saturating_add(1))?;
            }
            pos
        }
        _ => return Err(vm.lib_error("wrong number of arguments to 'insert'")),
    };
    let v = vm.get(args.base.saturating_add(args.nargs).saturating_sub(1));
    if !vm.heap.table(t).readonly
        && pos >= 1
        && let Ok(slot_idx) = usize::try_from(pos.saturating_sub(1))
        && slot_idx < vm.heap.table(t).array().len()
    {
        if let Some(slot) = vm.heap.table_mut(t).array_mut().get_mut(slot_idx) {
            *slot = v;
        }
        return Ok(0);
    }
    rawseti(vm, t, pos, v)?;
    Ok(0)
}

/// `luauF_tinsert`: `table.insert(t, v)` with no results wanted, on a
/// table that is not read-only.
pub(crate) fn fast_insert(
    vm: &mut Core,
    _: usize,
    nresults: i32,
    [a0, a1, _]: [Value; 3],
    nparams: usize,
) -> Option<usize> {
    let Value::Table(t) = a0 else { return None };
    if nparams != 2 || nresults > 0 || vm.heap.table(t).readonly {
        return None;
    }
    let n = vm.heap.table(t).len();
    if n < vm.heap.table(t).array().len() {
        if let Some(slot) = vm.heap.table_mut(t).array_mut().get_mut(n) {
            *slot = a1;
        }
        return Some(0);
    }
    let pos = i32::try_from(n).unwrap_or(i32::MAX).saturating_add(1);
    vm.raw_set(t, Value::Number(f64::from(pos)), a1).ok()?;
    Some(0)
}

fn remove(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let n = len_of(vm, t);
    let pos = vm.opt_integer(args, 2, n)?;
    if !(1 <= pos && pos <= n) {
        return Ok(0);
    }
    let v = vm.heap.table(t).get_int(i64::from(pos));
    vm.push(v)?;
    move_elements(vm, t, pos.saturating_add(1), n, pos)?;
    if !vm.heap.table(t).readonly
        && let Ok(slot_idx) = usize::try_from(n.saturating_sub(1))
        && slot_idx < vm.heap.table(t).array().len()
    {
        if let Some(slot) = vm.heap.table_mut(t).array_mut().get_mut(slot_idx) {
            *slot = Value::Nil;
        }
        return Ok(1);
    }
    rawseti(vm, t, n, Value::Nil)?;
    Ok(1)
}

fn check_function(vm: &mut Core, args: Args, n: usize) -> VmResult<Value> {
    match vm.arg(args, n) {
        Some(f @ Value::Function(_)) => Ok(f),
        _ => Err(vm.arg_type_error(args, n, "function")),
    }
}

/// C++ `luaL_getmetafield(L, 1, "__metatable")` as a test: does the
/// table's metatable protect it?
fn has_protected_metatable(vm: &Core, t: TableId) -> bool {
    vm.heap
        .table(t)
        .meta
        .is_some_and(|mt| !vm.heap.table(mt).get_str(vm.tm(Tm::Metatable)).is_nil())
}

fn readonly_error(vm: &mut Core) -> crate::error::Throw {
    vm.runtime_error("attempt to modify a readonly table")
}

/// Places `f(a, b)` at `at` and requests it as a counted call (C++
/// `lua_call`: not yieldable), continuing in `cont` with the one result in
/// `at`. The call is a frame, not Rust recursion (lane 4).
fn request_call2(
    vm: &mut Resume<'_>,
    at: usize,
    [f, a, b]: [Value; 3],
    cont: impl Into<crate::call::LibCont>,
) -> VmResult<usize> {
    vm.ensure_stack(at.saturating_add(3).saturating_add(MIN_STACK))?;
    vm.set(at, f);
    vm.set(at.saturating_add(1), a);
    vm.set(at.saturating_add(2), b);
    vm.exec.top = at.saturating_add(3);
    vm.request_call(at, 2, 1, CallMode::Counted, cont)
}

/// C++ `foreach`: calls `f(k, v)` for each entry, in `next` order, and
/// returns the first non-nil result.
fn foreach(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    vm.check_table(args, 1)?;
    check_function(vm, args, 2)?;
    // The key and value live in stack slots below the call, as C++ keeps
    // `lua_next`'s pair: both stay rooted across the callback (a weak-value
    // entry survives a callback that drops its argument and collects), and
    // `next` can look the key up again.
    let key_slot = vm.scratch();
    vm.ensure_stack(key_slot.saturating_add(2))?;
    vm.set(key_slot, Value::Nil);
    foreach_next(vm, args, key_slot)
}

/// `foreach` from the entry after the key in `key_slot`.
fn foreach_next(vm: &mut Resume<'_>, args: Args, key_slot: usize) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let f = vm.arg_or_nil(args, 2);
    let key = vm.get(key_slot);
    let table = vm.heap.table(t);
    let Some(cursor) = table.cursor_after(key) else {
        return Err(vm.runtime_error("invalid key to 'next'"));
    };
    let Some((_, k, v)) = table.next_from(cursor) else {
        vm.exec.top = key_slot;
        return Ok(0);
    };
    vm.set(key_slot, k);
    vm.set(key_slot.saturating_add(1), v);
    let at = key_slot.saturating_add(2);
    request_call2(vm, at, [f, k, v], ForeachCont { key_slot })
}

pub(crate) struct ForeachCont {
    key_slot: usize,
}

impl ForeachCont {
    pub(crate) fn resume(self, vm: &mut Resume<'_>, args: Args, _: Outcome) -> VmResult<usize> {
        let at = self.key_slot.saturating_add(2);
        if !vm.get(at).is_nil() {
            vm.exec.top = at.saturating_add(1);
            return Ok(1);
        }
        foreach_next(vm, args, self.key_slot)
    }
}

/// C++ `foreachi`: calls `f(i, t[i])` for `i` in `1..=#t`, `#t` taken once.
fn foreachi(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    check_function(vm, args, 2)?;
    let n = len_of(vm, t);
    let at = vm.scratch();
    foreachi_from(vm, args, ForeachiCont { at, i: 1, n })
}

/// `foreachi` from index `state.i`.
fn foreachi_from(vm: &mut Resume<'_>, args: Args, state: ForeachiCont) -> VmResult<usize> {
    if state.i > state.n {
        vm.exec.top = state.at;
        return Ok(0);
    }
    let t = vm.check_table(args, 1)?;
    let f = vm.arg_or_nil(args, 2);
    let v = vm.heap.table(t).get_int(i64::from(state.i));
    let i = Value::Number(f64::from(state.i));
    request_call2(vm, state.at, [f, i, v], state)
}

pub(crate) struct ForeachiCont {
    at: usize,
    i: i32,
    n: i32,
}

impl ForeachiCont {
    pub(crate) fn resume(self, vm: &mut Resume<'_>, args: Args, _: Outcome) -> VmResult<usize> {
        if !vm.get(self.at).is_nil() {
            vm.exec.top = self.at.saturating_add(1);
            return Ok(1);
        }
        let next = ForeachiCont {
            i: self.i.saturating_add(1),
            ..self
        };
        foreachi_from(vm, args, next)
    }
}

fn getn(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let n = len_of(vm, t);
    vm.ret(&[Value::Number(f64::from(n))])
}

/// C++ `maxn`: the largest positive numeric key, scanning the array part
/// and then the hash part.
fn maxn(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let max = vm.heap.table(t).max_number_key();
    vm.ret(&[Value::Number(max)])
}

/// C++ `tcreate`.
fn create(vm: &mut Core, args: Args) -> VmResult<usize> {
    let size = vm.check_integer(args, 1)?;
    let Ok(size) = usize::try_from(size) else {
        return Err(vm.arg_error(1, "size out of range"));
    };
    if size > MAXSIZE {
        return Err(vm.table_error(TableError::Overflow));
    }
    let t = vm.new_table(size, 0)?;
    if let Some(v) = vm.arg(args, 2).filter(|v| !v.is_nil()) {
        vm.heap.table_mut(t).array_mut().fill(v);
    }
    vm.ret(&[Value::Table(t)])
}

/// C++ `tfind`: the first index from `init` whose value equals `v`
/// (with `__eq`), scanning until the first nil. An `__eq` call is a frame
/// (`FindCont`), not Rust recursion.
fn find(vm: &mut Resume<'_>, args: Args) -> VmResult<usize> {
    vm.check_table(args, 1)?;
    vm.check_any(args, 2)?;
    let init = vm.opt_integer(args, 3, 1)?;
    if init < 1 {
        return Err(vm.arg_error(3, "index out of range"));
    }
    find_from(vm, args, init)
}

/// `find` from index `i`.
fn find_from(vm: &mut Resume<'_>, args: Args, mut i: i32) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let needle = vm.arg_or_nil(args, 2);
    loop {
        let e = vm.heap.table(t).get_int(i64::from(i));
        if e.is_nil() {
            break;
        }
        let equal = match vm.equal_step(needle, e) {
            Meta::Done(v) => v.truthy(),
            Meta::Call(call) => {
                let at = vm.scratch();
                let [a, b, _] = call.args;
                let cont = FindCont {
                    at,
                    i,
                    post: call.post,
                };
                return request_call2(vm, at, [call.f, a, b], cont);
            }
        };
        if equal {
            return vm.ret(&[Value::Number(f64::from(i))]);
        }
        match next_find_index(i) {
            Some(next) => i = next,
            None => break,
        }
    }
    vm.ret(&[Value::Nil])
}

/// C++ increments past `INT_MAX` (undefined); there is no index beyond it,
/// so the scan stops (the vendored VM does the same).
fn next_find_index(i: i32) -> Option<i32> {
    (i != i32::MAX).then(|| i.saturating_add(1))
}

pub(crate) struct FindCont {
    at: usize,
    i: i32,
    post: Post,
}

impl FindCont {
    pub(crate) fn resume(self, vm: &mut Resume<'_>, args: Args, _: Outcome) -> VmResult<usize> {
        let result = vm.get(self.at);
        vm.exec.top = self.at;
        if vm.apply_post(self.post, result)?.truthy() {
            return vm.ret(&[Value::Number(f64::from(self.i))]);
        }
        match next_find_index(self.i) {
            Some(next) => find_from(vm, args, next),
            None => vm.ret(&[Value::Nil]),
        }
    }
}

fn clear(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    if vm.heap.table(t).readonly {
        return Err(readonly_error(vm));
    }
    vm.heap.table_mut(t).clear();
    Ok(0)
}

fn freeze(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    if vm.heap.table(t).readonly {
        return Err(vm.arg_error(1, "table is already frozen"));
    }
    if has_protected_metatable(vm, t) {
        return Err(vm.arg_error(1, "table has a protected metatable"));
    }
    vm.heap.table_mut(t).readonly = true;
    vm.ret(&[Value::Table(t)])
}

fn isfrozen(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    let frozen = vm.heap.table(t).readonly;
    vm.ret(&[Value::Boolean(frozen)])
}

fn clone(vm: &mut Core, args: Args) -> VmResult<usize> {
    let t = vm.check_table(args, 1)?;
    if has_protected_metatable(vm, t) {
        return Err(vm.arg_error(1, "table has a protected metatable"));
    }
    // C++ `luaH_clone`: the same parts, contents and metatable, neither
    // read-only nor `safeenv`. `clone_table` checks and charges the copy.
    let id = vm.heap.clone_table(t)?;
    vm.heap.table_mut(id).readonly = false;
    vm.heap.table_mut(id).safeenv = false;
    vm.ret(&[Value::Table(id)])
}

/// C++ `tmove`: `a2[t..] = a1[f..=e]`, returning `a2` (default `a1`).
fn tmove(vm: &mut Core, host: &mut dyn Dispatch, args: Args) -> VmResult<usize> {
    let src = vm.check_table(args, 1)?;
    let f = i64::from(vm.check_integer(args, 2)?);
    let e = i64::from(vm.check_integer(args, 3)?);
    let t = i64::from(vm.check_integer(args, 4)?);
    let tt = if vm.arg_or_nil(args, 5).is_nil() {
        1
    } else {
        5
    };
    let dst = vm.check_table(args, tt)?;
    if e >= f {
        // All of these are `int` values in C++; in `i64` none of the
        // arithmetic below can overflow, so saturation never applies.
        let int_max = i64::from(i32::MAX);
        if !(f > 0 || e < int_max.saturating_add(f)) {
            return Err(vm.arg_error(3, "too many elements to move"));
        }
        let n = e.saturating_sub(f).saturating_add(1);
        if t > int_max.saturating_sub(n).saturating_add(1) {
            return Err(vm.arg_error(4, "destination wrap around"));
        }
        if vm.heap.table(dst).readonly {
            return Err(readonly_error(vm));
        }
        let max_elems = vm
            .heap
            .table(src)
            .slot_count()
            .max(vm.heap.table(dst).slot_count());
        let sparse = n > 32 && usize::try_from(n / 2).is_ok_and(|half| half > max_elems);
        let size = i64::try_from(vm.heap.table(dst).array().len()).unwrap_or(i64::MAX);
        let t1 = t.saturating_sub(1);
        let grown = t1.saturating_add(n);
        if t > 0 && t1 <= size && grown > size {
            vm.resize_array(dst, usize::try_from(grown).unwrap_or(usize::MAX))?;
        }
        move_between(vm, host, src, dst, Range { f, n, t }, sparse)?;
    }
    vm.ret(&[Value::Table(dst)])
}

/// A `table.move` request: `n >= 1` elements from `f` to `t`, all within
/// `int` range (checked by `tmove`).
#[derive(Clone, Copy)]
struct Range {
    f: i64,
    n: i64,
    t: i64,
}

impl Range {
    fn last(self) -> i64 {
        self.f.saturating_add(self.n).saturating_sub(1)
    }

    /// The `k`th (source, destination) index pair, in copy order.
    fn pair(self, k: i64, backwards: bool) -> (i64, i64) {
        let k = if backwards {
            self.n.saturating_sub(1).saturating_sub(k)
        } else {
            k
        };
        (self.f.saturating_add(k), self.t.saturating_add(k))
    }
}

/// C++ `moveelements` (with `LuauTableMoveTimeoutFix`, which the product
/// profile turns on): the array fast path, the sparse path for ranges much
/// larger than both tables, and the element loop otherwise. The fast path
/// and the loop store the same values, so one loop serves both.
fn move_between(
    vm: &mut Core,
    host: &mut dyn Dispatch,
    src: TableId,
    dst: TableId,
    r: Range,
    sparse: bool,
) -> VmResult<()> {
    let backwards = !(r.t > r.last() || r.t <= r.f || src != dst);
    let src_size = i64::try_from(vm.heap.table(src).array().len()).unwrap_or(i64::MAX);
    let dst_size = i64::try_from(vm.heap.table(dst).array().len()).unwrap_or(i64::MAX);
    let in_arrays = r.f >= 1
        && r.t >= 1
        && r.f.saturating_sub(1).saturating_add(r.n) <= src_size
        && r.t.saturating_sub(1).saturating_add(r.n) <= dst_size;
    if in_arrays
        && let (Ok(src_start), Ok(dst_start), Ok(len)) = (
            usize::try_from(r.f.saturating_sub(1)),
            usize::try_from(r.t.saturating_sub(1)),
            usize::try_from(r.n),
        )
    {
        if !vm.interrupt_on || len <= 65_536 {
            if vm.interrupt_on {
                vm.interrupt(host)?;
            }
            if vm
                .heap
                .copy_table_array_slice(src, src_start, dst, dst_start, len)
            {
                return Ok(());
            }
        } else {
            const CHUNK: usize = 65_536;
            let mut remaining = len;
            let mut offset = 0usize;
            while remaining > 0 {
                vm.interrupt(host)?;
                let step = remaining.min(CHUNK);
                let chunk_off = if backwards {
                    remaining.saturating_sub(step)
                } else {
                    offset
                };
                if !vm.heap.copy_table_array_slice(
                    src,
                    src_start.saturating_add(chunk_off),
                    dst,
                    dst_start.saturating_add(chunk_off),
                    step,
                ) {
                    break;
                }
                remaining = remaining.saturating_sub(step);
                offset = offset.saturating_add(step);
            }
            if remaining == 0 {
                return Ok(());
            }
        }
    }
    if sparse && !in_arrays {
        return move_sparse(vm, src, dst, r);
    }
    for k in 0..r.n {
        if vm.interrupt_on && (k & 1023) == 1023 {
            vm.interrupt(host)?;
        }
        let (from, to) = r.pair(k, backwards);
        let v = vm.heap.table(src).get_int(from);
        vm.raw_set(dst, Value::Number(to as f64), v)?;
    }
    Ok(())
}

/// An integer key in `first..=last` (C++ `tovalidintkey`).
fn valid_int_key(key: Value, first: i64, last: i64) -> Option<i64> {
    let Value::Number(x) = key else {
        return None;
    };
    if x < first as f64 || x > last as f64 {
        return None;
    }
    let i = x as i64;
    (i as f64 == x).then_some(i)
}

/// The sparse `table.move` path: iterate the entries that exist instead of
/// the range. As in C++, the source entries in range are first copied into
/// a temporary table (charged like any table, and rooted in a stack slot),
/// so overlapping moves within one table see the original values.
fn move_sparse(vm: &mut Core, src: TableId, dst: TableId, r: Range) -> VmResult<()> {
    let te = r.t.saturating_add(r.n).saturating_sub(1);
    let saved_top = vm.exec.top;
    let tmp = vm.new_table(0, 0)?;
    vm.push(Value::Table(tmp))?;
    let mut cursor = 0;
    while let Some((next, k, v)) = vm.heap.table(src).next_from(cursor) {
        if let Some(i) = valid_int_key(k, r.f, r.last()) {
            vm.raw_set(tmp, Value::Number(i as f64), v)?;
        }
        cursor = next;
    }
    // Clear the destination range while iterating: storing nil over an
    // existing entry never grows or moves the table, so the cursor stays
    // valid.
    let mut cursor = 0;
    while let Some((next, k, _)) = vm.heap.table(dst).next_from(cursor) {
        if let Some(i) = valid_int_key(k, r.t, te) {
            vm.raw_set(dst, Value::Number(i as f64), Value::Nil)?;
        }
        cursor = next;
    }
    let mut cursor = 0;
    while let Some((next, k, v)) = vm.heap.table(tmp).next_from(cursor) {
        if let Value::Number(i) = k {
            let to = (i as i64).saturating_sub(r.f).saturating_add(r.t);
            vm.raw_set(dst, Value::Number(to as f64), v)?;
        }
        cursor = next;
    }
    vm.exec.top = saved_top;
    Ok(())
}
