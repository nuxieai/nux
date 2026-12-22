//! Operations with metamethod fallbacks (C++ `lvmutils.cpp`, `ltm.cpp`):
//! indexing, arithmetic, comparison, concatenation, length, `tostring`.
//!
//! Each operation has a step form (`*_step`) that does the work up to the
//! metamethod call and returns that call as a [`MetaCall`] instead of
//! making it. The interpreter pushes the call as a frame (`call.rs`); a
//! library continuation can request it. Code that needs the result in
//! place passes the step to the driver's `HostedVm::meta_now`, which makes
//! the call from Rust through `call_value` (bounded by
//! `Limits::max_reentry`).

use crate::error::VmResult;
use crate::num::{format_i64_bytes, format_num_bytes, str2d};
use crate::value::{StrId, TableId, Value};
use crate::vm::{Core, Tm};

/// An arithmetic operation (C++ `TMS` from `TM_ADD` to `TM_UNM`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Unm,
    Idiv,
}

impl Arith {
    fn tm(self) -> Tm {
        match self {
            Arith::Add => Tm::Add,
            Arith::Sub => Tm::Sub,
            Arith::Mul => Tm::Mul,
            Arith::Div => Tm::Div,
            Arith::Mod => Tm::Mod,
            Arith::Pow => Tm::Pow,
            Arith::Unm => Tm::Unm,
            Arith::Idiv => Tm::Idiv,
        }
    }

    /// The metamethod name without `__`, as the error message prints it.
    fn opname(self) -> &'static str {
        match self {
            Arith::Add => "add",
            Arith::Sub => "sub",
            Arith::Mul => "mul",
            Arith::Div => "div",
            Arith::Mod => "mod",
            Arith::Pow => "pow",
            Arith::Unm => "unm",
            Arith::Idiv => "idiv",
        }
    }

    /// The operation on two vectors, component by component (C++
    /// `luaV_doarith`'s vector case): `+ - * / //` and unary minus (on
    /// `b`); `None` for `%` and `^`, which go to the metamethod.
    #[inline]
    pub(crate) fn vectors(self, b: [f32; 3], c: [f32; 3]) -> Option<Value> {
        let f = |x: f32, y: f32| match self {
            Arith::Add => Some(x + y),
            Arith::Sub => Some(x - y),
            Arith::Mul => Some(x * y),
            Arith::Div => Some(x / y),
            Arith::Idiv => Some(vidiv(x, y)),
            Arith::Unm => Some(-x),
            Arith::Mod | Arith::Pow => None,
        };
        Some(Value::Vector([
            f(b[0], c[0])?,
            f(b[1], c[1])?,
            f(b[2], c[2])?,
        ]))
    }

    /// A vector and a number (`n op v` when `number_first`): `* / //`
    /// only; `None` for the rest, which go to the metamethod.
    #[inline]
    pub(crate) fn vector_number(self, v: [f32; 3], n: f32, number_first: bool) -> Option<Value> {
        let f = |x: f32| {
            let (x, y) = if number_first { (n, x) } else { (x, n) };
            match self {
                Arith::Mul => Some(x * y),
                Arith::Div => Some(x / y),
                Arith::Idiv => Some(vidiv(x, y)),
                _ => None,
            }
        };
        Some(Value::Vector([f(v[0])?, f(v[1])?, f(v[2])?]))
    }

    /// The register arms' vector case: two vectors, or a vector and a
    /// number. A string operand (coercion), a metamethod and an error stay
    /// in the general tail ([`Core::arith_step`]).
    #[inline]
    pub(crate) fn vector(self, b: Value, c: Value) -> Option<Value> {
        match (b, c) {
            (Value::Vector(vb), Value::Vector(vc)) => self.vectors(vb, vc),
            (Value::Vector(v), Value::Number(n)) => self.vector_number(v, n as f32, false),
            (Value::Number(n), Value::Vector(v)) => self.vector_number(v, n as f32, true),
            _ => None,
        }
    }

    /// The operation on numbers (C++ `luai_num*`).
    #[inline]
    pub(crate) fn number(self, a: f64, b: f64) -> f64 {
        match self {
            Arith::Add => a + b,
            Arith::Sub => a - b,
            Arith::Mul => a * b,
            Arith::Div => a / b,
            Arith::Mod => a - (a / b).floor() * b,
            Arith::Pow => a.powf(b),
            Arith::Unm => -a,
            Arith::Idiv => (a / b).floor(),
        }
    }
}

/// A metamethod call an operation needs before it can finish.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MetaCall {
    pub(crate) f: Value,
    pub(crate) args: [Value; 3],
    pub(crate) nargs: usize,
    /// 1, or 0 for `__newindex`.
    pub(crate) nresults: i32,
    /// What the operation makes of the first result.
    pub(crate) post: Post,
}

impl MetaCall {
    fn new(f: Value, args: [Value; 3], nargs: usize, post: Post) -> MetaCall {
        MetaCall {
            f,
            args,
            nargs,
            nresults: 1,
            post,
        }
    }
}

/// How an operation turns a metamethod's first result into its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Post {
    /// The result as it is.
    Value,
    /// `Boolean(truthy)`: comparisons.
    Truthy,
    /// `Boolean(!truthy)`: `a <= b` as `not (b < a)`.
    Falsy,
    /// A number, or "'__len' must return a number".
    Len,
    /// A string (numbers converted), or "'__tostring' must return a string".
    ToString,
}

/// An operation's outcome: its value, or the metamethod call it needs.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Meta {
    Done(Value),
    Call(MetaCall),
}

/// One step of `luaV_concat`.
pub(crate) enum ConcatStep {
    Done,
    /// Call `call`; store its result at `slot`; continue with `total` and
    /// `last`.
    Call {
        call: MetaCall,
        slot: usize,
        total: usize,
        last: usize,
    },
}

/// C++ `luai_numidiv` on a vector component (double-precision division before
/// `floor`, matching Luau's `float(floor(double(a) / double(b)))`).
#[inline(always)]
pub(crate) fn vidiv(a: f32, b: f32) -> f32 {
    (f64::from(a) / f64::from(b)).floor() as f32
}

impl Core {
    /// Applies `post` to a metamethod's first result.
    pub(crate) fn apply_post(&mut self, post: Post, v: Value) -> VmResult<Value> {
        match post {
            Post::Value => Ok(v),
            Post::Truthy => Ok(Value::Boolean(v.truthy())),
            Post::Falsy => Ok(Value::Boolean(!v.truthy())),
            Post::Len => {
                if matches!(v, Value::Number(_)) {
                    Ok(v)
                } else {
                    Err(self.runtime_error("'__len' must return a number"))
                }
            }
            Post::ToString => match self.coerce_to_str(v)? {
                Some(id) => Ok(Value::String(id)),
                None => Err(self.lib_error("'__tostring' must return a string")),
            },
        }
    }

    // ---- coercions ---------------------------------------------------

    /// C++ `luaV_tonumber`: a number, or a string that reads as one.
    pub(crate) fn to_number(&self, value: Value) -> Option<f64> {
        match value {
            Value::Number(n) => Some(n),
            Value::String(id) => str2d(self.heap.str_bytes(id)),
            _ => None,
        }
    }

    /// C++ `luaV_tostring` on a value: a string, or a number rendered.
    pub(crate) fn coerce_to_str(&mut self, value: Value) -> VmResult<Option<StrId>> {
        match value {
            Value::String(id) => Ok(Some(id)),
            Value::Number(n) => {
                let mut buf = [0u8; 32];
                Ok(Some(self.heap.intern(format_num_bytes(n, &mut buf))?))
            }
            _ => Ok(None),
        }
    }

    // ---- indexing ----------------------------------------------------

    /// C++ `luaV_gettable`, up to its `__index` call.
    pub(crate) fn get_table_step(&mut self, object: Value, key: Value) -> VmResult<Meta> {
        self.index_chain(object, key, false)
    }

    /// [`Core::get_table_step`] for table `t`, whose raw `key` the caller
    /// read as nil: the chain starts at its metatable, so the lookup is not
    /// made twice (`GETTABLEKS`, docs/luau-safe-vm-register-window.md,
    /// 4.4).
    pub(crate) fn get_table_miss_step(&mut self, t: TableId, key: Value) -> VmResult<Meta> {
        self.index_chain(Value::Table(t), key, true)
    }

    /// C++ `luaV_gettable`'s loop from `object`; `missed`: the first
    /// table's raw lookup was already made, and found nil.
    fn index_chain(&mut self, object: Value, key: Value, mut missed: bool) -> VmResult<Meta> {
        let mut t = object;
        for _ in 0..self.limits.max_meta_chain {
            let tm = if let Value::Table(id) = t {
                let table = self.heap.table(id);
                if !std::mem::take(&mut missed) {
                    let res = table.get(key);
                    if !res.is_nil() {
                        return Ok(Meta::Done(res));
                    }
                }
                match self.fast_tm(table.meta, Tm::Index) {
                    None => return Ok(Meta::Done(Value::Nil)),
                    Some(tm) => tm,
                }
            } else {
                let tm = self.tm_by_obj(t, Tm::Index);
                if tm.is_nil() {
                    return Err(self.index_error(t, key));
                }
                tm
            };
            if let Value::Function(_) = tm {
                return Ok(Meta::Call(MetaCall::new(
                    tm,
                    [t, key, Value::Nil],
                    2,
                    Post::Value,
                )));
            }
            t = tm;
        }
        Err(self.runtime_error("'__index' chain too long; possible loop"))
    }

    /// C++ `luaV_settable`, up to its `__newindex` call.
    pub(crate) fn set_table_step(
        &mut self,
        object: Value,
        key: Value,
        value: Value,
    ) -> VmResult<Meta> {
        let mut t = object;
        for _ in 0..self.limits.max_meta_chain {
            let tm = if let Value::Table(id) = t {
                let table = self.heap.table(id);
                let tm = if table.get(key).is_nil() {
                    self.fast_tm(table.meta, Tm::NewIndex)
                } else {
                    None
                };
                match tm {
                    None => {
                        if table.readonly {
                            return Err(self.runtime_error("attempt to modify a readonly table"));
                        }
                        self.raw_set(id, key, value)?;
                        return Ok(Meta::Done(Value::Nil));
                    }
                    Some(tm) => tm,
                }
            } else {
                let tm = self.tm_by_obj(t, Tm::NewIndex);
                if tm.is_nil() {
                    return Err(self.index_error(t, key));
                }
                tm
            };
            if let Value::Function(_) = tm {
                return Ok(Meta::Call(MetaCall {
                    nresults: 0,
                    ..MetaCall::new(tm, [t, key, value], 3, Post::Value)
                }));
            }
            t = tm;
        }
        Err(self.runtime_error("'__newindex' chain too long; possible loop"))
    }

    // ---- arithmetic --------------------------------------------------

    /// C++ `luaV_doarith`, up to its metamethod call.
    pub(crate) fn arith_step(&mut self, op: Arith, b: Value, c: Value) -> VmResult<Meta> {
        let vector = match (b, c) {
            (Value::Vector(vb), Value::Vector(vc)) => op.vectors(vb, vc),
            (Value::Vector(v), _) => self
                .to_number(c)
                .and_then(|n| op.vector_number(v, n as f32, false)),
            (_, Value::Vector(v)) => self
                .to_number(b)
                .and_then(|n| op.vector_number(v, n as f32, true)),
            _ => None,
        };
        if let Some(v) = vector {
            return Ok(Meta::Done(v));
        }
        if let (Some(nb), Some(nc)) = (self.to_number(b), self.to_number(c)) {
            return Ok(Meta::Done(Value::Number(op.number(nb, nc))));
        }
        if let Some(call) = self.bin_tm(b, c, op.tm()) {
            return Ok(Meta::Call(call));
        }
        let t1 = self.obj_type_name(b);
        let t2 = self.obj_type_name(c);
        let message = if t1 == t2 {
            format!("attempt to perform arithmetic ({}) on {t1}", op.opname())
        } else {
            format!(
                "attempt to perform arithmetic ({}) on {t1} and {t2}",
                op.opname()
            )
        };
        Err(self.runtime_error(message))
    }

    /// The call `call_bin_tm` makes, if there is a metamethod.
    fn bin_tm(&self, a: Value, b: Value, tm: Tm) -> Option<MetaCall> {
        let mut f = self.tm_by_obj(a, tm);
        if f.is_nil() {
            f = self.tm_by_obj(b, tm);
        }
        if f.is_nil() {
            return None;
        }
        Some(MetaCall::new(f, [a, b, Value::Nil], 2, Post::Value))
    }

    // ---- comparison --------------------------------------------------

    #[cold]
    #[inline(never)]
    fn order_error(&mut self, a: Value, b: Value, op: &str) -> crate::error::VmErr {
        let t1 = self.obj_type_name(a);
        let t2 = self.obj_type_name(b);
        self.runtime_error(format!("attempt to compare {t1} {op} {t2}"))
    }

    /// C++ `call_orderTM`: `None` when the operands have no common
    /// metamethod for `tm`.
    fn order_tm(&self, a: Value, b: Value, tm: Tm, post: Post) -> Option<MetaCall> {
        let tm1 = self.tm_by_obj(a, tm);
        if tm1.is_nil() {
            return None;
        }
        let tm2 = self.tm_by_obj(b, tm);
        if !tm1.raw_eq(tm2) {
            return None;
        }
        Some(MetaCall::new(tm1, [a, b, Value::Nil], 2, post))
    }

    /// C++ `luaV_lessthan`, up to its `__lt` call; the value is a boolean.
    pub(crate) fn less_than_step(&mut self, l: Value, r: Value) -> VmResult<Meta> {
        match (l, r) {
            (Value::Number(a), Value::Number(b)) => Ok(Meta::Done(Value::Boolean(a < b))),
            (Value::String(a), Value::String(b)) => Ok(Meta::Done(Value::Boolean(
                self.heap.str_bytes(a) < self.heap.str_bytes(b),
            ))),
            _ if !l.same_type(r) => Err(self.order_error(l, r, "<")),
            _ => match self.order_tm(l, r, Tm::Lt, Post::Truthy) {
                Some(call) => Ok(Meta::Call(call)),
                None => Err(self.order_error(l, r, "<")),
            },
        }
    }

    /// C++ `luaV_lessequal` (`__le`, else `not (r < l)` through `__lt`), up
    /// to its metamethod call; the value is a boolean.
    pub(crate) fn less_equal_step(&mut self, l: Value, r: Value) -> VmResult<Meta> {
        match (l, r) {
            (Value::Number(a), Value::Number(b)) => Ok(Meta::Done(Value::Boolean(a <= b))),
            (Value::String(a), Value::String(b)) => Ok(Meta::Done(Value::Boolean(
                self.heap.str_bytes(a) <= self.heap.str_bytes(b),
            ))),
            _ if !l.same_type(r) => Err(self.order_error(l, r, "<=")),
            _ => {
                if let Some(call) = self.order_tm(l, r, Tm::Le, Post::Truthy) {
                    return Ok(Meta::Call(call));
                }
                match self.order_tm(r, l, Tm::Lt, Post::Falsy) {
                    Some(call) => Ok(Meta::Call(call)),
                    None => Err(self.order_error(l, r, "<=")),
                }
            }
        }
    }

    /// C++ `get_compTM`: the `__eq` both metatables agree on.
    fn comp_tm(&self, mt1: Option<TableId>, mt2: Option<TableId>) -> Option<Value> {
        let tm1 = self.fast_tm(mt1, Tm::Eq)?;
        if mt1 == mt2 {
            return Some(tm1);
        }
        let tm2 = self.fast_tm(mt2, Tm::Eq)?;
        if tm1.raw_eq(tm2) { Some(tm1) } else { None }
    }

    /// C++ `luaV_equalobj`: raw equality, with `__eq` for tables (called even
    /// for the same table, as C++ does); the value is a boolean.
    pub(crate) fn equal_step(&self, a: Value, b: Value) -> Meta {
        match (a, b) {
            (Value::Table(x), Value::Table(y)) => {
                let mt1 = self.heap.table(x).meta;
                let mt2 = self.heap.table(y).meta;
                match self.comp_tm(mt1, mt2) {
                    None => Meta::Done(Value::Boolean(x == y)),
                    Some(tm) => Meta::Call(MetaCall::new(tm, [a, b, Value::Nil], 2, Post::Truthy)),
                }
            }
            // C++ `luaV_equalobj`'s `LUA_TUSERDATA` case: as for tables.
            (Value::Userdata(x), Value::Userdata(y)) => {
                let mt1 = self.heap.userdata(x).meta;
                let mt2 = self.heap.userdata(y).meta;
                match self.comp_tm(mt1, mt2) {
                    None => Meta::Done(Value::Boolean(x == y)),
                    Some(tm) => Meta::Call(MetaCall::new(tm, [a, b, Value::Nil], 2, Post::Truthy)),
                }
            }
            // The interpreter compares integers exactly (`luau_execute`'s
            // `LUA_TINTEGER` case); `rawequal` compares their doubles.
            (Value::Integer(x), Value::Integer(y)) => Meta::Done(Value::Boolean(x == y)),
            _ => Meta::Done(Value::Boolean(a.raw_eq(b))),
        }
    }

    // ---- length ------------------------------------------------------

    /// C++ `luaV_dolen`, up to its `__len` call.
    pub(crate) fn length_step(&mut self, value: Value) -> VmResult<Meta> {
        let tm = match value {
            Value::Table(id) => {
                let table = self.heap.table(id);
                match self.fast_tm(table.meta, Tm::Len) {
                    None => return Ok(Meta::Done(Value::Number(table.len() as f64))),
                    Some(tm) => tm,
                }
            }
            Value::String(id) => {
                return Ok(Meta::Done(Value::Number(
                    self.heap.str_bytes(id).len() as f64
                )));
            }
            _ => self.tm_by_obj(value, Tm::Len),
        };
        if tm.is_nil() {
            return Err(self.type_error(value, "get length of"));
        }
        Ok(Meta::Call(MetaCall::new(
            tm,
            [value, Value::Nil, Value::Nil],
            2,
            Post::Len,
        )))
    }

    // ---- concatenation -------------------------------------------------

    /// C++ `luaV_concat`: concatenates the `total` slots ending at `last`
    /// (inclusive) right to left, in place, up to its next `__concat` call;
    /// the result is in the first slot.
    pub(crate) fn concat_step(&mut self, total: usize, last: usize) -> VmResult<ConcatStep> {
        let mut total = total;
        let mut last = last;
        let mut num_buf = [0u8; 32];
        while total > 1 {
            let top = last.saturating_add(1);
            let a_slot = top.saturating_sub(2);
            let b_slot = top.saturating_sub(1);
            let a = self.get(a_slot);
            let b = self.get(b_slot);
            let a_ok = matches!(a, Value::String(_) | Value::Number(_));
            let b_ok = matches!(b, Value::String(_) | Value::Number(_));
            if !(a_ok && b_ok) {
                match self.bin_tm(a, b, Tm::Concat) {
                    Some(call) => {
                        // Two operands become one.
                        return Ok(ConcatStep::Call {
                            call,
                            slot: a_slot,
                            total: total.saturating_sub(1),
                            last: last.saturating_sub(1),
                        });
                    }
                    None => {
                        let t1 = self.obj_type_name(a);
                        let t2 = self.obj_type_name(b);
                        return Err(
                            self.runtime_error(format!("attempt to concatenate {t1} with {t2}"))
                        );
                    }
                }
            }
            let n;
            if let Value::String(b_id) = b
                && self.heap.str_bytes(b_id).is_empty()
            {
                n = 2;
                if let Value::Number(num) = a {
                    let id = self.heap.intern(format_num_bytes(num, &mut num_buf))?;
                    self.set(a_slot, Value::String(id));
                }
            } else {
                // Collect as many string/number operands as possible, right to
                // left, without interning intermediate numbers.
                let mut length = match b {
                    Value::String(id) => self.heap.str_bytes(id).len(),
                    Value::Number(num) => format_num_bytes(num, &mut num_buf).len(),
                    _ => 0,
                };
                if length > self.limits.max_string_bytes {
                    return Err(self.runtime_error("string length overflow"));
                }
                let mut count = 1usize;
                while count < total {
                    let slot = top.saturating_sub(count.saturating_add(1));
                    let l = match self.get(slot) {
                        Value::String(id) => self.heap.str_bytes(id).len(),
                        Value::Number(num) => format_num_bytes(num, &mut num_buf).len(),
                        _ => break,
                    };
                    if l > self.limits.max_string_bytes.saturating_sub(length) {
                        return Err(self.runtime_error("string length overflow"));
                    }
                    length = length.saturating_add(l);
                    count = count.saturating_add(1);
                }
                n = count;
                let id = if length <= 256 {
                    let mut stack_buf = [0u8; 256];
                    let mut pos = 0usize;
                    for i in (1..=n).rev() {
                        let bytes = match self.get(top.saturating_sub(i)) {
                            Value::String(id) => self.heap.str_bytes(id),
                            Value::Number(num) => format_num_bytes(num, &mut num_buf),
                            _ => b"",
                        };
                        let end = pos.saturating_add(bytes.len());
                        if let Some(dst) = stack_buf.get_mut(pos..end) {
                            dst.copy_from_slice(bytes);
                        }
                        pos = end;
                    }
                    self.heap.intern(stack_buf.get(..pos).unwrap_or(b""))?
                } else {
                    self.heap.check_alloc(length)?;
                    let mut buffer = Vec::with_capacity(length);
                    for i in (1..=n).rev() {
                        match self.get(top.saturating_sub(i)) {
                            Value::String(id) => buffer.extend_from_slice(self.heap.str_bytes(id)),
                            Value::Number(num) => {
                                buffer.extend_from_slice(format_num_bytes(num, &mut num_buf));
                            }
                            _ => {}
                        }
                    }
                    self.heap.intern(&buffer)?
                };
                self.set(top.saturating_sub(n), Value::String(id));
            }
            total = total.saturating_sub(n.saturating_sub(1));
            last = last.saturating_sub(n.saturating_sub(1));
        }
        Ok(ConcatStep::Done)
    }

    // ---- tostring ----------------------------------------------------

    /// C++ `luaL_tolstring` up to its `__tostring` call (the driver's
    /// `HostedVm::tostring_value` makes it); the value is a string.
    pub(crate) fn tostring_step(&mut self, value: Value) -> VmResult<Meta> {
        if let Some(mt) = self.metatable(value) {
            let f = self.heap.table(mt).get_str(self.tm(Tm::ToString));
            if !f.is_nil() {
                // `luaL_tolstring` calls `__tostring` with the object alone.
                return Ok(Meta::Call(MetaCall::new(
                    f,
                    [value, Value::Nil, Value::Nil],
                    1,
                    Post::ToString,
                )));
            }
        }
        self.tostring_plain(value)
            .map(|id| Meta::Done(Value::String(id)))
    }

    /// The default rendering, without `__tostring`.
    pub(crate) fn tostring_plain(&mut self, value: Value) -> VmResult<StrId> {
        match value {
            Value::Nil => Ok(self.type_name_str(Value::Nil)),
            Value::Boolean(true) => Ok(self.str_true),
            Value::Boolean(false) => Ok(self.str_false),
            Value::Number(n) => {
                let mut buf = [0u8; 32];
                self.heap.intern(format_num_bytes(n, &mut buf))
            }
            // `luai_int2str`: plain decimal digits, no suffix.
            Value::Integer(i) => {
                let mut buf = [0u8; 32];
                let s = format_i64_bytes(i, &mut buf);
                self.heap.intern(s)
            }
            Value::Vector(v) => {
                let mut b0 = [0u8; 32];
                let mut b1 = [0u8; 32];
                let mut b2 = [0u8; 32];
                let s0 = format_num_bytes(f64::from(v[0]), &mut b0);
                let s1 = format_num_bytes(f64::from(v[1]), &mut b1);
                let s2 = format_num_bytes(f64::from(v[2]), &mut b2);
                let mut out = [0u8; 104];
                let mut pos = 0usize;
                for part in [s0, b", ".as_slice(), s1, b", ".as_slice(), s2] {
                    let end = pos.saturating_add(part.len());
                    if let Some(dst) = out.get_mut(pos..end) {
                        dst.copy_from_slice(part);
                    }
                    pos = end;
                }
                self.heap.intern(out.get(..pos).unwrap_or(b""))
            }
            Value::String(id) => Ok(id),
            other => {
                let text = format!(
                    "{}: 0x{:016x}",
                    other.type_name(),
                    self.pseudo_address(other)
                );
                self.heap.intern(text.as_bytes())
            }
        }
    }

    /// A stable stand-in for C++'s encoded object pointer: the arena id with
    /// the kind in the high bits. Differs from C++ by design.
    pub(crate) fn pseudo_address(&self, value: Value) -> u64 {
        match value {
            Value::Table(id) => (1 << 32) | u64::from(id.0),
            Value::Function(id) => (2 << 32) | u64::from(id.0),
            Value::String(id) => (3 << 32) | u64::from(id.index),
            Value::UpRef(id) => (4 << 32) | u64::from(id.0),
            Value::Thread(id) => (5 << 32) | u64::from(id.0),
            Value::Buffer(id) => (6 << 32) | u64::from(id.0),
            Value::Userdata(id) => (7 << 32) | u64::from(id.0),
            Value::LightUserdata(p, _) => p,
            _ => 0,
        }
    }
}
