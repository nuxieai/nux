//! The builtin fast table (C++ `luauF_table`, `lbuiltins.cpp`):
//! docs/luau-safe-vm-call-path.md, section 4.2.
//!
//! The compiler writes a builtin's id into `FASTCALL*` when a call names a
//! library function it knows (`math.abs`, `type`, `Vector.dot`, ...). Under
//! `safeenv` the handler (`interp.rs`) runs the id's fast body here instead
//! of the call: no frame, no argument window, no result move. A body that
//! does not apply (a wrong type, a count it does not handle) returns
//! `None` and the `CALL` that follows runs the library function, which
//! raises the library's error. Every body is ported from its vendored
//! `luau_f_*` (C++ Luau's `VM/src/lbuiltins.cpp`), bail conditions
//! included, and lives beside its library function in `libs/`; the two
//! share one computation where their results agree.
//!
//! Where the vendored body cannot fail but this VM's can (an allocation
//! over the memory budget), the body returns `None` too: the library
//! function then meets the same limit and raises the memory error.
//!
//! Ids 94 to 132 (`integer.*` and `buffer.readinteger`/`writeinteger`) are
//! emitted only under `LuauIntegerFastcalls`, which the pinned compiler
//! profiles leave off; their bodies are ported all the same (decision 2)
//! and checked by unit tests (`libs/integer.rs`).

use crate::heap::Heap;
use crate::libs::{base, bit32, buffer, integer, math, string, table, vector};
use crate::value::{StrId, TableId, Value};
use crate::vm::{Core, Tm};

/// A fast body: the VM, the result register `ra` (the call's function
/// slot), the results the call wants (`-1` for all), up to three
/// arguments by value, and the argument count. A fourth and later
/// argument is in register `ra + 1 + i` (only the variadic `FASTCALL`
/// form has more than three). Writes its results from `ra` and returns
/// their count, or `None` to fall through to the `CALL`.
pub(crate) type FastFn = fn(&mut Core, usize, i32, [Value; 3], usize) -> Option<usize>;

#[derive(Clone, Copy)]
pub(crate) struct FastEntry {
    pub(crate) f: FastFn,
    /// The body may allocate: the handler runs the safepoint after it.
    pub(crate) allocates: bool,
}

/// Out-of-line transcendental unary math builtins so external `libm` calls do
/// not bloat `run_frames` or clobber its callee-saved FP registers.
#[inline(never)]
fn try_inline1_libm(id: u8, x: f64) -> Option<Value> {
    let r = match id {
        3 => x.acos(),
        4 => x.asin(),
        6 => x.atan(),
        8 => x.cosh(),
        9 => x.cos(),
        11 => x.exp(),
        16 => x.log10(),
        17 => x.ln(),
        23 => x.sinh(),
        24 => x.sin(),
        26 => x.tanh(),
        27 => x.tan(),
        _ => return None,
    };
    Some(Value::Number(r))
}

/// Out-of-line string-to-number parse for `FASTCALL1` `tonumber(s)`.
#[inline(never)]
fn tonumber_str(heap: &Heap, s: StrId) -> Value {
    crate::num::str2d(heap.str_bytes(s)).map_or(Value::Nil, Value::Number)
}

/// Out-of-line `typeof(v)` when `v` may have a `__type` metatable field
/// (`String`, `Vector`, or `Userdata`).
#[inline(never)]
fn typeof_with_meta(
    a0: Value,
    heap: &Heap,
    type_names: &[StrId; 12],
    tm_type: StrId,
    string_meta: Option<TableId>,
    vector_meta: Option<TableId>,
) -> Value {
    let mt = match a0 {
        Value::String(_) => string_meta,
        Value::Vector(_) => vector_meta,
        Value::Userdata(id) => heap.userdata(id).meta,
        _ => None,
    };
    if let Some(mt) = mt
        && let Value::String(name) = heap.table(mt).get_str(tm_type)
    {
        return Value::String(name);
    }
    Value::String(type_names.get(a0.type_index()).copied().unwrap_or_default())
}

/// Out-of-line `getmetatable(v)` when `v` has a metatable.
#[inline(never)]
fn getmetatable_of(heap: &Heap, mt: TableId, tm_metatable: StrId) -> Value {
    let protected = heap.table(mt).get_str(tm_metatable);
    if protected.is_nil() {
        Value::Table(mt)
    } else {
        protected
    }
}

/// Pure 1-argument builtin fast path for `FASTCALL1`, executed inline inside
/// the interpreter's register window without dropping `regs` or indirect calls.
#[inline(always)]
pub(crate) fn try_inline1(
    id: u8,
    a0: &Value,
    heap: &Heap,
    type_names: &[StrId; 12],
    tm_names: &[StrId; 22],
    string_meta: Option<TableId>,
    vector_meta: Option<TableId>,
) -> Option<Value> {
    match id {
        // math unary (hardware instructions inline)
        2 => match *a0 {
            Value::Number(x) => Some(Value::Number(x.abs())),
            _ => None,
        },
        7 => match *a0 {
            Value::Number(x) => Some(Value::Number(x.ceil())),
            _ => None,
        },
        10 => match *a0 {
            Value::Number(x) => Some(Value::Number(x / (std::f64::consts::PI / 180.0))),
            _ => None,
        },
        12 => match *a0 {
            Value::Number(x) => Some(Value::Number(x.floor())),
            _ => None,
        },
        22 => match *a0 {
            Value::Number(x) => Some(Value::Number(x * (std::f64::consts::PI / 180.0))),
            _ => None,
        },
        25 => match *a0 {
            Value::Number(x) => Some(Value::Number(x.sqrt())),
            _ => None,
        },
        // math unary (libm transcendentals out of line)
        3 | 4 | 6 | 8 | 9 | 11 | 16 | 17 | 23 | 24 | 26 | 27 => match *a0 {
            Value::Number(x) => try_inline1_libm(id, x),
            _ => None,
        },
        // bit32 unary
        30 => match *a0 {
            Value::Number(x) => Some(Value::Number(f64::from(!bit32::num2unsigned(x)))),
            _ => None,
        },
        40 => Some(Value::String(
            type_names.get(a0.type_index()).copied().unwrap_or_default(),
        )),
        43 => match *a0 {
            Value::String(s) => Some(Value::Number(heap.str_bytes(s).len() as f64)),
            _ => None,
        },
        44 => match *a0 {
            Value::String(_) | Value::Vector(_) | Value::Userdata(_) => Some(typeof_with_meta(
                *a0,
                heap,
                type_names,
                tm_names.get(Tm::Type as usize).copied().unwrap_or_default(),
                string_meta,
                vector_meta,
            )),
            other => Some(Value::String(
                type_names
                    .get(other.type_index())
                    .copied()
                    .unwrap_or_default(),
            )),
        },
        47 => match *a0 {
            Value::Number(x) => Some(Value::Number(if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            })),
            _ => None,
        },
        48 => match *a0 {
            Value::Number(x) => Some(Value::Number(x.round())),
            _ => None,
        },
        55 => match *a0 {
            Value::Number(x) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x).leading_zeros(),
            ))),
            _ => None,
        },
        56 => match *a0 {
            Value::Number(x) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x).trailing_zeros(),
            ))),
            _ => None,
        },
        58 => match *a0 {
            Value::Table(t) => Some(Value::Number(heap.table(t).len() as f64)),
            Value::String(s) => Some(Value::Number(heap.str_bytes(s).len() as f64)),
            _ => None,
        },
        60 => {
            let mt = match *a0 {
                Value::Table(t) => heap.table(t).meta,
                Value::String(_) => string_meta,
                Value::Vector(_) => vector_meta,
                Value::Userdata(id) => heap.userdata(id).meta,
                _ => None,
            };
            Some(match mt {
                None => Value::Nil,
                Some(mt) => getmetatable_of(
                    heap,
                    mt,
                    tm_names
                        .get(Tm::Metatable as usize)
                        .copied()
                        .unwrap_or_default(),
                ),
            })
        }
        62 => match *a0 {
            Value::Number(x) => Some(Value::Number(x)),
            Value::String(s) => Some(tonumber_str(heap, s)),
            _ => Some(Value::Nil),
        },
        64 => match *a0 {
            Value::Number(x) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x).swap_bytes(),
            ))),
            _ => None,
        },
        // vector unary
        78 | 250 => match *a0 {
            Value::Vector(v) => Some(Value::Number(vector::magnitude_fast(v))),
            _ => None,
        },
        79 => match *a0 {
            Value::Vector([x, y, z]) => {
                let inv = 1.0 / (x * x + y * y + z * z).sqrt();
                Some(Value::Vector([x * inv, y * inv, z * inv]))
            }
            _ => None,
        },
        82 => match *a0 {
            Value::Vector([x, y, z]) => Some(Value::Vector([x.floor(), y.floor(), z.floor()])),
            _ => None,
        },
        83 => match *a0 {
            Value::Vector([x, y, z]) => Some(Value::Vector([x.ceil(), y.ceil(), z.ceil()])),
            _ => None,
        },
        84 => match *a0 {
            Value::Vector([x, y, z]) => Some(Value::Vector([x.abs(), y.abs(), z.abs()])),
            _ => None,
        },
        85 => match *a0 {
            Value::Vector([x, y, z]) => Some(Value::Vector([
                vector::signf(x),
                vector::signf(y),
                vector::signf(z),
            ])),
            _ => None,
        },
        91 => match *a0 {
            Value::Number(x) => Some(Value::Boolean(x.is_nan())),
            _ => None,
        },
        92 => match *a0 {
            Value::Number(x) => Some(Value::Boolean(x.is_infinite())),
            _ => None,
        },
        93 => match *a0 {
            Value::Number(x) => Some(Value::Boolean(x.is_finite())),
            _ => None,
        },
        243 => match *a0 {
            Value::Number(x) => Some(Value::Number(f64::from(x as f32))),
            _ => None,
        },
        248 => match *a0 {
            Value::Vector([x, y, z]) => {
                Some(Value::Number(f64::from(z.mul_add(z, x.mul_add(x, y * y)))))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Out-of-line binary math builtins that call `libm` or have multi-step
/// scaling (`atan2`, `fmod`, `ldexp`, `log`, `pow`).
#[inline(never)]
fn try_inline2_libm(id: u8, x: f64, y: f64) -> Option<Value> {
    let r = match id {
        5 => x.atan2(y),
        13 => x % y,
        15 => math::ldexp_fast(x, y as i32),
        17 => math::log_base(x, Some(y)),
        21 => x.powf(y),
        _ => return None,
    };
    Some(Value::Number(r))
}

#[inline(always)]
fn buf_read<const N: usize>(heap: &Heap, a0: &Value, a1: &Value) -> Option<[u8; N]> {
    let (&Value::Buffer(id), &Value::Number(offset)) = (a0, a1) else {
        return None;
    };
    let start = (offset as i32) as u32 as usize;
    let buf = heap.buffer(id);
    let end = start.checked_add(N)?;
    buf.get(start..end)?.try_into().ok()
}

#[inline(always)]
fn buf_write<const N: usize>(heap: &mut Heap, a0: &Value, a1: &Value, bytes: [u8; N]) -> bool {
    let (&Value::Buffer(id), &Value::Number(offset)) = (a0, a1) else {
        return false;
    };
    let start = (offset as i32) as u32 as usize;
    let Some(end) = start.checked_add(N) else {
        return false;
    };
    if let Some(dst) = heap.buffer_mut(id).get_mut(start..end) {
        dst.copy_from_slice(&bytes);
        return true;
    }
    false
}

/// Pure 2-argument builtin fast path for `FASTCALL2` / `FASTCALL2K`.
#[inline(always)]
pub(crate) fn try_inline2(id: u8, a0: &Value, a1: &Value, heap: &Heap) -> Option<Value> {
    match id {
        5 | 13 | 15 | 17 | 21 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => try_inline2_libm(id, x, y),
            _ => None,
        },
        18 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Number(if y > x { y } else { x })),
            _ => None,
        },
        19 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Number(if y < x { y } else { x })),
            _ => None,
        },
        28 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(s)) => {
                let s = s as i32 as u32;
                (s < 32).then(|| {
                    Value::Number(f64::from(
                        (bit32::num2unsigned(x) as i32).wrapping_shr(s) as u32
                    ))
                })
            }
            _ => None,
        },
        29 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x) & bit32::num2unsigned(y),
            ))),
            _ => None,
        },
        31 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x) | bit32::num2unsigned(y),
            ))),
            _ => None,
        },
        32 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x) ^ bit32::num2unsigned(y),
            ))),
            _ => None,
        },
        33 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Boolean(
                (bit32::num2unsigned(x) & bit32::num2unsigned(y)) != 0,
            )),
            _ => None,
        },
        34 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(f)) => {
                let f = f as i32 as u32;
                (f < 32)
                    .then(|| Value::Number(f64::from(bit32::num2unsigned(x).wrapping_shr(f) & 1)))
            }
            _ => None,
        },
        35 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(s)) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x).rotate_left(s as i32 as u32),
            ))),
            _ => None,
        },
        36 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(s)) => {
                let s = s as i32 as u32;
                (s < 32).then(|| Value::Number(f64::from(bit32::num2unsigned(x).wrapping_shl(s))))
            }
            _ => None,
        },
        38 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(s)) => Some(Value::Number(f64::from(
                bit32::num2unsigned(x).rotate_right(s as i32 as u32),
            ))),
            _ => None,
        },
        39 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(s)) => {
                let s = s as i32 as u32;
                (s < 32).then(|| Value::Number(f64::from(bit32::num2unsigned(x).wrapping_shr(s))))
            }
            _ => None,
        },
        50 => match *a0 {
            Value::Table(t) => Some(heap.table(t).get(*a1)),
            _ => None,
        },
        51 => Some(Value::Boolean(a0.raw_eq(*a1))),
        54 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Vector([x as f32, y as f32, 0.0])),
            _ => None,
        },
        59 => match (*a0, *a1) {
            (Value::Number(x), Value::Number(fw)) => {
                let fw = fw as i32;
                let f = (fw & 31) as u32;
                let w1 = (fw >> 5) as u32;
                let m = !0xffff_fffe_u32.wrapping_shl(w1);
                Some(Value::Number(f64::from(
                    bit32::num2unsigned(x).wrapping_shr(f) & m,
                )))
            }
            _ => None,
        },
        // buffer.read*
        65 => buf_read::<1>(heap, a0, a1).map(|b| Value::Number(f64::from(i8::from_le_bytes(b)))),
        66 => buf_read::<1>(heap, a0, a1).map(|b| Value::Number(f64::from(u8::from_le_bytes(b)))),
        68 => buf_read::<2>(heap, a0, a1).map(|b| Value::Number(f64::from(i16::from_le_bytes(b)))),
        69 => buf_read::<2>(heap, a0, a1).map(|b| Value::Number(f64::from(u16::from_le_bytes(b)))),
        71 => buf_read::<4>(heap, a0, a1).map(|b| Value::Number(f64::from(i32::from_le_bytes(b)))),
        72 => buf_read::<4>(heap, a0, a1).map(|b| Value::Number(f64::from(u32::from_le_bytes(b)))),
        74 => buf_read::<4>(heap, a0, a1).map(|b| Value::Number(f64::from(f32::from_le_bytes(b)))),
        76 => buf_read::<8>(heap, a0, a1).map(|b| Value::Number(f64::from_le_bytes(b))),
        80 => match (*a0, *a1) {
            (Value::Vector(a), Value::Vector(b)) => Some(Value::Vector([
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ])),
            _ => None,
        },
        81 | 249 => match (*a0, *a1) {
            (Value::Vector(a), Value::Vector(b)) => Some(Value::Number(vector::dot_fast(a, b))),
            _ => None,
        },
        87 => match (*a0, *a1) {
            (Value::Vector(a), Value::Vector(b)) => Some(Value::Vector([
                if b[0] < a[0] { b[0] } else { a[0] },
                if b[1] < a[1] { b[1] } else { a[1] },
                if b[2] < a[2] { b[2] } else { a[2] },
            ])),
            _ => None,
        },
        88 => match (*a0, *a1) {
            (Value::Vector(a), Value::Vector(b)) => Some(Value::Vector([
                if b[0] > a[0] { b[0] } else { a[0] },
                if b[1] > a[1] { b[1] } else { a[1] },
                if b[2] > a[2] { b[2] } else { a[2] },
            ])),
            _ => None,
        },
        _ => None,
    }
}

/// Pure 3-argument builtin fast path for `FASTCALL3`.
#[inline(always)]
pub(crate) fn try_inline3(id: u8, a0: &Value, a1: &Value, a2: &Value) -> Option<Value> {
    match id {
        18 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => {
                let m = if y > x { y } else { x };
                Some(Value::Number(if z > m { z } else { m }))
            }
            _ => None,
        },
        19 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => {
                let m = if y < x { y } else { x };
                Some(Value::Number(if z < m { z } else { m }))
            }
            _ => None,
        },
        29 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => Some(Value::Number(
                f64::from(bit32::num2unsigned(x) & bit32::num2unsigned(y) & bit32::num2unsigned(z)),
            )),
            _ => None,
        },
        31 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => Some(Value::Number(
                f64::from(bit32::num2unsigned(x) | bit32::num2unsigned(y) | bit32::num2unsigned(z)),
            )),
            _ => None,
        },
        32 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => Some(Value::Number(
                f64::from(bit32::num2unsigned(x) ^ bit32::num2unsigned(y) ^ bit32::num2unsigned(z)),
            )),
            _ => None,
        },
        33 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => Some(Value::Boolean(
                (bit32::num2unsigned(x) & bit32::num2unsigned(y) & bit32::num2unsigned(z)) != 0,
            )),
            _ => None,
        },
        34 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(f), Value::Number(w)) => {
                let f = f as i32;
                let w = w as i32;
                if f >= 0 && w > 0 && i64::from(f).saturating_add(i64::from(w)) <= 32 {
                    let m = !0xffff_fffe_u32.wrapping_shl(w.wrapping_sub(1) as u32);
                    Some(Value::Number(f64::from(
                        bit32::num2unsigned(x).wrapping_shr(f as u32) & m,
                    )))
                } else {
                    None
                }
            }
            _ => None,
        },
        37 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(v), Value::Number(f)) => {
                let f = f as i32 as u32;
                if f < 32 {
                    let n = bit32::num2unsigned(x);
                    let v = bit32::num2unsigned(v);
                    let r = (n & !1u32.wrapping_shl(f)) | (v & 1).wrapping_shl(f);
                    Some(Value::Number(f64::from(r)))
                } else {
                    None
                }
            }
            _ => None,
        },
        46 => match (*a0, *a1, *a2) {
            (Value::Number(v), Value::Number(lo), Value::Number(hi)) if lo <= hi => {
                let r = if v < lo { lo } else { v };
                Some(Value::Number(if r > hi { hi } else { r }))
            }
            _ => None,
        },
        54 => match (*a0, *a1, *a2) {
            (Value::Number(x), Value::Number(y), Value::Number(z)) => {
                Some(Value::Vector([x as f32, y as f32, z as f32]))
            }
            _ => None,
        },
        86 => match (*a0, *a1, *a2) {
            (Value::Vector(v), Value::Vector(lo), Value::Vector(hi))
                if lo[0] <= hi[0] && lo[1] <= hi[1] && lo[2] <= hi[2] =>
            {
                Some(Value::Vector([
                    vector::clampf(v[0], lo[0], hi[0]),
                    vector::clampf(v[1], lo[1], hi[1]),
                    vector::clampf(v[2], lo[2], hi[2]),
                ]))
            }
            _ => None,
        },
        87 => match (*a0, *a1, *a2) {
            (Value::Vector(a), Value::Vector(b), Value::Vector(c)) => {
                let m0 = if b[0] < a[0] { b[0] } else { a[0] };
                let m1 = if b[1] < a[1] { b[1] } else { a[1] };
                let m2 = if b[2] < a[2] { b[2] } else { a[2] };
                Some(Value::Vector([
                    if c[0] < m0 { c[0] } else { m0 },
                    if c[1] < m1 { c[1] } else { m1 },
                    if c[2] < m2 { c[2] } else { m2 },
                ]))
            }
            _ => None,
        },
        88 => match (*a0, *a1, *a2) {
            (Value::Vector(a), Value::Vector(b), Value::Vector(c)) => {
                let m0 = if b[0] > a[0] { b[0] } else { a[0] };
                let m1 = if b[1] > a[1] { b[1] } else { a[1] };
                let m2 = if b[2] > a[2] { b[2] } else { a[2] };
                Some(Value::Vector([
                    if c[0] > m0 { c[0] } else { m0 },
                    if c[1] > m1 { c[1] } else { m1 },
                    if c[2] > m2 { c[2] } else { m2 },
                ]))
            }
            _ => None,
        },
        89 => match (*a0, *a1, *a2) {
            (Value::Number(a), Value::Number(b), Value::Number(t)) => {
                Some(Value::Number(if t == 1.0 { b } else { a + (b - a) * t }))
            }
            _ => None,
        },
        90 | 252 => match (*a0, *a1, *a2) {
            (Value::Vector(a), Value::Vector(b), Value::Number(t)) => {
                let t = t as f32;
                let lf = |x: f32, y: f32| if t == 1.0 { y } else { (y - x).mul_add(t, x) };
                Some(Value::Vector([
                    lf(a[0], b[0]),
                    lf(a[1], b[1]),
                    lf(a[2], b[2]),
                ]))
            }
            _ => None,
        },
        _ => None,
    }
}

/// 0-result 3-argument buffer write fast path for `FASTCALL3`.
#[inline(always)]
pub(crate) fn try_inline3_write(
    id: u8,
    a0: &Value,
    a1: &Value,
    a2: &Value,
    heap: &mut Heap,
) -> bool {
    let Value::Number(x) = *a2 else {
        return false;
    };
    match id {
        67 => buf_write(heap, a0, a1, (bit32::num2unsigned(x) as u8).to_le_bytes()),
        70 => buf_write(heap, a0, a1, (bit32::num2unsigned(x) as u16).to_le_bytes()),
        73 => buf_write(heap, a0, a1, bit32::num2unsigned(x).to_le_bytes()),
        75 => buf_write(heap, a0, a1, (x as f32).to_le_bytes()),
        77 => buf_write(heap, a0, a1, x.to_le_bytes()),
        _ => false,
    }
}

/// The entry for builtin `id`, if it has a fast body.
#[inline]
pub(crate) fn entry(id: u8) -> Option<FastEntry> {
    FAST.get(usize::from(id)).copied().flatten()
}

/// Argument `i` (0-based) of a fast call: one of the three passed by value,
/// or a register above them.
#[inline]
pub(crate) fn arg(vm: &Core, ra: usize, args: &[Value; 3], i: usize) -> Value {
    match args.get(i) {
        Some(&v) => v,
        None => vm.get(ra.saturating_add(1).saturating_add(i)),
    }
}

const fn plain(f: FastFn) -> Option<FastEntry> {
    Some(FastEntry {
        f,
        allocates: false,
    })
}

const fn allocating(f: FastFn) -> Option<FastEntry> {
    Some(FastEntry { f, allocates: true })
}

/// `luauF_table`, indexed by the compiler's `LuauBuiltinFunction` id.
static FAST: [Option<FastEntry>; 256] = table();

const fn table() -> [Option<FastEntry>; 256] {
    let mut t: [Option<FastEntry>; 256] = [None; 256];
    t[1] = plain(base::fast_assert);
    t[2] = plain(math::fast_abs);
    t[3] = plain(math::fast_acos);
    t[4] = plain(math::fast_asin);
    t[5] = plain(math::fast_atan2);
    t[6] = plain(math::fast_atan);
    t[7] = plain(math::fast_ceil);
    t[8] = plain(math::fast_cosh);
    t[9] = plain(math::fast_cos);
    t[10] = plain(math::fast_deg);
    t[11] = plain(math::fast_exp);
    t[12] = plain(math::fast_floor);
    t[13] = plain(math::fast_fmod);
    t[14] = plain(math::fast_frexp);
    t[15] = plain(math::fast_ldexp);
    t[16] = plain(math::fast_log10);
    t[17] = plain(math::fast_log);
    t[18] = plain(math::fast_max);
    t[19] = plain(math::fast_min);
    t[20] = plain(math::fast_modf);
    t[21] = plain(math::fast_pow);
    t[22] = plain(math::fast_rad);
    t[23] = plain(math::fast_sinh);
    t[24] = plain(math::fast_sin);
    t[25] = plain(math::fast_sqrt);
    t[26] = plain(math::fast_tanh);
    t[27] = plain(math::fast_tan);
    t[28] = plain(bit32::fast_arshift);
    t[29] = plain(bit32::fast_band);
    t[30] = plain(bit32::fast_bnot);
    t[31] = plain(bit32::fast_bor);
    t[32] = plain(bit32::fast_bxor);
    t[33] = plain(bit32::fast_btest);
    t[34] = plain(bit32::fast_extract);
    t[35] = plain(bit32::fast_lrotate);
    t[36] = plain(bit32::fast_lshift);
    t[37] = plain(bit32::fast_replace);
    t[38] = plain(bit32::fast_rrotate);
    t[39] = plain(bit32::fast_rshift);
    t[40] = plain(base::fast_type);
    t[41] = plain(string::fast_byte);
    t[42] = allocating(string::fast_char);
    t[43] = plain(string::fast_len);
    t[44] = plain(base::fast_typeof);
    t[45] = allocating(string::fast_sub);
    t[46] = plain(math::fast_clamp);
    t[47] = plain(math::fast_sign);
    t[48] = plain(math::fast_round);
    t[49] = allocating(base::fast_rawset);
    t[50] = plain(base::fast_rawget);
    t[51] = plain(base::fast_rawequal);
    t[52] = allocating(table::fast_insert);
    t[53] = plain(table::fast_unpack);
    t[54] = plain(vector::fast_create);
    t[55] = plain(bit32::fast_countlz);
    t[56] = plain(bit32::fast_countrz);
    t[57] = plain(base::fast_select);
    t[58] = plain(base::fast_rawlen);
    t[59] = plain(bit32::fast_extractk);
    t[60] = plain(base::fast_getmetatable);
    t[61] = plain(base::fast_setmetatable);
    t[62] = plain(base::fast_tonumber);
    t[63] = allocating(base::fast_tostring);
    t[64] = plain(bit32::fast_byteswap);
    t[65] = plain(buffer::fast_readi8);
    t[66] = plain(buffer::fast_readu8);
    t[67] = plain(buffer::fast_writeu8);
    t[68] = plain(buffer::fast_readi16);
    t[69] = plain(buffer::fast_readu16);
    t[70] = plain(buffer::fast_writeu16);
    t[71] = plain(buffer::fast_readi32);
    t[72] = plain(buffer::fast_readu32);
    t[73] = plain(buffer::fast_writeu32);
    t[74] = plain(buffer::fast_readf32);
    t[75] = plain(buffer::fast_writef32);
    t[76] = plain(buffer::fast_readf64);
    t[77] = plain(buffer::fast_writef64);
    t[78] = plain(vector::fast_magnitude);
    t[79] = plain(vector::fast_normalize);
    t[80] = plain(vector::fast_cross);
    t[81] = plain(vector::fast_dot);
    t[82] = plain(vector::fast_floor);
    t[83] = plain(vector::fast_ceil);
    t[84] = plain(vector::fast_abs);
    t[85] = plain(vector::fast_sign);
    t[86] = plain(vector::fast_clamp);
    t[87] = plain(vector::fast_min);
    t[88] = plain(vector::fast_max);
    t[89] = plain(math::fast_lerp);
    t[90] = plain(vector::fast_lerp);
    t[91] = plain(math::fast_isnan);
    t[92] = plain(math::fast_isinf);
    t[93] = plain(math::fast_isfinite);
    t[94] = plain(integer::fast_create);
    t[95] = plain(integer::fast_tonumber);
    t[96] = plain(integer::fast_neg);
    t[97] = plain(integer::fast_add);
    t[98] = plain(integer::fast_sub);
    t[99] = plain(integer::fast_mul);
    t[100] = plain(integer::fast_div);
    t[101] = plain(integer::fast_min);
    t[102] = plain(integer::fast_max);
    t[103] = plain(integer::fast_rem);
    t[104] = plain(integer::fast_idiv);
    t[105] = plain(integer::fast_udiv);
    t[106] = plain(integer::fast_urem);
    t[107] = plain(integer::fast_mod);
    t[108] = plain(integer::fast_clamp);
    t[109] = plain(integer::fast_band);
    t[110] = plain(integer::fast_bor);
    t[111] = plain(integer::fast_bnot);
    t[112] = plain(integer::fast_bxor);
    t[113] = plain(integer::fast_lt);
    t[114] = plain(integer::fast_le);
    t[115] = plain(integer::fast_ult);
    t[116] = plain(integer::fast_ule);
    t[117] = plain(integer::fast_gt);
    t[118] = plain(integer::fast_ge);
    t[119] = plain(integer::fast_ugt);
    t[120] = plain(integer::fast_uge);
    t[121] = plain(integer::fast_lshift);
    t[122] = plain(integer::fast_rshift);
    t[123] = plain(integer::fast_arshift);
    t[124] = plain(integer::fast_lrotate);
    t[125] = plain(integer::fast_rrotate);
    t[126] = plain(integer::fast_extract);
    t[127] = plain(integer::fast_btest);
    t[128] = plain(integer::fast_countrz);
    t[129] = plain(integer::fast_countlz);
    t[130] = plain(integer::fast_bswap);
    t[131] = plain(buffer::fast_readinteger);
    t[132] = plain(buffer::fast_writeinteger);
    // The Rive tail. 244 is reserved and stays missing.
    t[243] = plain(math::fast_fround);
    t[245] = plain(vector::fast_rive_distance);
    t[246] = plain(vector::fast_rive_distance_squared);
    t[247] = plain(vector::fast_rive_origin);
    t[248] = plain(vector::fast_rive_length_squared);
    t[249] = plain(vector::fast_dot);
    t[250] = plain(vector::fast_magnitude);
    t[251] = plain(vector::fast_rive_normalize);
    t[252] = plain(vector::fast_lerp);
    t[253] = plain(vector::fast_rive_cross);
    t[254] = plain(vector::fast_rive_scale_and_add);
    t[255] = plain(vector::fast_rive_scale_and_sub);
    t
}

/// The bodies that take one number and give one (`luauF_abs` and the
/// rest): `nparams >= 1`, `nresults <= 1`, a number argument.
macro_rules! fast_number1 {
    ($name:ident, $f:expr) => {
        pub(crate) fn $name(
            vm: &mut Core,
            ra: usize,
            nresults: i32,
            [a0, ..]: [Value; 3],
            nparams: usize,
        ) -> Option<usize> {
            let Value::Number(x) = a0 else { return None };
            if nparams < 1 || nresults > 1 {
                return None;
            }
            let f: fn(f64) -> Value = $f;
            vm.set(ra, f(x));
            Some(1)
        }
    };
}

/// The bodies that take two numbers and give one (`luauF_atan2`, `pow`,
/// `fmod`, `ldexp`): `nparams >= 2`, `nresults <= 1`.
macro_rules! fast_number2 {
    ($name:ident, $f:expr) => {
        pub(crate) fn $name(
            vm: &mut Core,
            ra: usize,
            nresults: i32,
            [a0, a1, _]: [Value; 3],
            nparams: usize,
        ) -> Option<usize> {
            let (Value::Number(x), Value::Number(y)) = (a0, a1) else {
                return None;
            };
            if nparams < 2 || nresults > 1 {
                return None;
            }
            let f: fn(f64, f64) -> Value = $f;
            vm.set(ra, f(x, y));
            Some(1)
        }
    };
}

pub(crate) use {fast_number1, fast_number2};

#[cfg(test)]
mod tests {
    /// Every id the vendored table fills is filled here, and no other.
    #[test]
    fn the_table_has_the_vendored_ids() {
        let filled: Vec<usize> = (0..256)
            .filter(|&i| u8::try_from(i).ok().and_then(super::entry).is_some())
            .collect();
        let mut want: Vec<usize> = (1..=132).collect();
        want.push(243);
        want.extend(245..=255);
        assert_eq!(filled, want);
    }
}
