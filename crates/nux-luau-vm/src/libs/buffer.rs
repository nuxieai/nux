//! The `buffer` library (C++ `lbuflib.cpp`), with `readinteger` and
//! `writeinteger` (the `LuauIntegerLibrary` table, which every profile the
//! harnesses run opens).
//!
//! The fast bodies (`fastcall.rs`, C++ `luauF_readinteger`,
//! `luauF_writefp` and the rest) compute what the library functions compute
//! on the inputs they accept and fall through on the others (an offset out
//! of bounds, a non-number). Values are little-endian.
//!
//! Allocating builtins: `create` and `fromstring` (a buffer, charged by
//! `Heap::new_buffer` before it is allocated), `tostring` and `readstring`
//! (a string, charged by `Heap::intern`).

use crate::error::VmResult;
use crate::heap::MAX_BUFFER_SIZE;
use crate::native::{Args, NativeFn, plain};
use crate::value::{BufId, Value};
use crate::vm::Core;

impl Core {
    /// C++ `luaL_checkbuffer`.
    pub(crate) fn check_buffer_arg(&mut self, args: Args, n: usize) -> VmResult<BufId> {
        match self.arg(args, n) {
            Some(Value::Buffer(id)) => Ok(id),
            _ => Err(self.arg_type_error(args, n, "buffer")),
        }
    }

    /// A new zero-filled buffer value (C++ `lua_newbuffer`).
    pub(crate) fn new_buffer(&mut self, len: usize) -> VmResult<BufId> {
        if len > MAX_BUFFER_SIZE {
            return Err(self.runtime_error("memory allocation error: block too big"));
        }
        self.heap.new_buffer(len)
    }
}

/// C++ `isoutofbounds`: the offset is read as unsigned, so a negative one
/// is out of bounds too.
fn out_of_bounds(offset: i32, len: usize, size: usize) -> bool {
    u64::from(offset as u32).saturating_add(size as u64) > len as u64
}

/// The byte range `offset .. offset + size` of a buffer of `len` bytes,
/// or the bounds error.
fn range(vm: &mut Core, offset: i32, len: usize, size: usize) -> VmResult<std::ops::Range<usize>> {
    if out_of_bounds(offset, len, size) {
        return Err(vm.lib_error("buffer access out of bounds"));
    }
    let start = offset as u32 as usize;
    Ok(start..start.saturating_add(size))
}

fn create(vm: &mut Core, args: Args) -> VmResult<usize> {
    let size = vm.check_integer(args, 1)?;
    if size < 0 {
        return Err(vm.arg_error(1, "size"));
    }
    let id = vm.new_buffer(size.unsigned_abs() as usize)?;
    vm.ret(&[Value::Buffer(id)])
}

fn fromstring(vm: &mut Core, args: Args) -> VmResult<usize> {
    let s = vm.check_string(args, 1)?;
    let len = vm.heap.str_bytes(s).len();
    let id = vm.new_buffer(len)?;
    let bytes = vm.heap.str_rc(s);
    vm.heap.buffer_mut(id).copy_from_slice(&bytes);
    vm.ret(&[Value::Buffer(id)])
}

fn tostring(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let id = vm.heap.intern_buffer_slice(id, None)?;
    vm.ret(&[Value::String(id)])
}

fn len(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let n = vm.heap.buffer(id).len();
    vm.ret(&[Value::Number(n as f64)])
}

/// Reads `n` (<= 8) bytes at argument 2's offset into the prefix of `[u8; 8]`.
#[inline(never)]
fn read_bytes_n(vm: &mut Core, args: Args, n: usize) -> VmResult<[u8; 8]> {
    let id = vm.check_buffer_arg(args, 1)?;
    let offset = vm.check_integer(args, 2)?;
    let len = vm.heap.buffer(id).len();
    let r = range(vm, offset, len, n)?;
    let mut out = [0u8; 8];
    if let (Some(src), Some(dst)) = (vm.heap.buffer(id).get(r), out.get_mut(..n)) {
        dst.copy_from_slice(src);
    }
    Ok(out)
}

#[inline(never)]
fn read_number_op(
    vm: &mut Core,
    args: Args,
    n: usize,
    decode: fn([u8; 8]) -> f64,
) -> VmResult<usize> {
    let b = read_bytes_n(vm, args, n)?;
    vm.ret(&[Value::Number(decode(b))])
}

#[inline(never)]
fn check_buf_offset(vm: &mut Core, args: Args) -> VmResult<(BufId, i32)> {
    let id = vm.check_buffer_arg(args, 1)?;
    let offset = vm.check_integer(args, 2)?;
    Ok((id, offset))
}

#[inline(never)]
fn write_slice(vm: &mut Core, id: BufId, offset: i32, bytes: &[u8]) -> VmResult<usize> {
    let len = vm.heap.buffer(id).len();
    let r = range(vm, offset, len, bytes.len())?;
    if let Some(dst) = vm.heap.buffer_mut(id).get_mut(r) {
        dst.copy_from_slice(bytes);
    }
    Ok(0)
}

#[inline(never)]
fn write_uint(vm: &mut Core, args: Args, n: usize) -> VmResult<usize> {
    // `luaL_checkunsigned`, then the low bytes (C++ copies the
    // first `sizeof(T)` bytes of the `uint32`).
    let (id, offset) = check_buf_offset(vm, args)?;
    let bytes = vm.check_unsigned(args, 3)?.to_le_bytes();
    write_slice(vm, id, offset, bytes.get(..n).unwrap_or(&bytes))
}

fn readi8(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 1, |b| f64::from(b[0] as i8))
}
fn readu8(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 1, |b| f64::from(b[0]))
}
fn readi16(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 2, |b| f64::from(i16::from_le_bytes([b[0], b[1]])))
}
fn readu16(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 2, |b| f64::from(u16::from_le_bytes([b[0], b[1]])))
}
fn readi32(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 4, |b| {
        f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    })
}
fn readu32(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 4, |b| {
        f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    })
}
fn readf32(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 4, |b| {
        f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    })
}
fn readf64(vm: &mut Core, args: Args) -> VmResult<usize> {
    read_number_op(vm, args, 8, f64::from_le_bytes)
}

fn writeu8(vm: &mut Core, args: Args) -> VmResult<usize> {
    write_uint(vm, args, 1)
}
fn writeu16(vm: &mut Core, args: Args) -> VmResult<usize> {
    write_uint(vm, args, 2)
}
fn writeu32(vm: &mut Core, args: Args) -> VmResult<usize> {
    write_uint(vm, args, 4)
}

fn writef32(vm: &mut Core, args: Args) -> VmResult<usize> {
    let (id, offset) = check_buf_offset(vm, args)?;
    let bytes = (vm.check_number(args, 3)? as f32).to_le_bytes();
    write_slice(vm, id, offset, &bytes)
}

fn writef64(vm: &mut Core, args: Args) -> VmResult<usize> {
    let (id, offset) = check_buf_offset(vm, args)?;
    let bytes = vm.check_number(args, 3)?.to_le_bytes();
    write_slice(vm, id, offset, &bytes)
}

fn readinteger(vm: &mut Core, args: Args) -> VmResult<usize> {
    let v = i64::from_le_bytes(read_bytes_n(vm, args, 8)?);
    vm.ret(&[Value::Integer(v)])
}

fn writeinteger(vm: &mut Core, args: Args) -> VmResult<usize> {
    let (id, offset) = check_buf_offset(vm, args)?;
    let bytes = match vm.arg(args, 3) {
        // `luaL_checkinteger64` takes the integer type only.
        Some(Value::Integer(v)) => v.to_le_bytes(),
        _ => return Err(vm.arg_type_error(args, 3, "integer")),
    };
    write_slice(vm, id, offset, &bytes)
}

// ---- fast bodies -----------------------------------------------------------

/// The byte range a fast body reads or writes: C++ `checkoutofbounds` on
/// the offset converted to `int`.
fn fast_range(vm: &Core, id: BufId, offset: f64, size: usize) -> Option<std::ops::Range<usize>> {
    let offset = offset as i32;
    let len = vm.heap.buffer(id).len();
    if out_of_bounds(offset, len, size) {
        return None;
    }
    let start = offset as u32 as usize;
    Some(start..start.saturating_add(size))
}

/// All `buffer.read*` and `buffer.write*` fastcall builtins.
#[inline(never)]
pub(crate) fn fast_dispatch(
    vm: &mut Core,
    id: u8,
    ra: usize,
    nresults: i32,
    [a0, a1, a2]: [Value; 3],
    nparams: usize,
) -> Option<usize> {
    let (Value::Buffer(buf), Value::Number(offset)) = (a0, a1) else {
        return None;
    };
    match id {
        65 | 66 | 68 | 69 | 71 | 72 | 74 | 76 | 131 => {
            if nparams < 2 || nresults > 1 {
                return None;
            }
            let size = match id {
                65 | 66 => 1,
                68 | 69 => 2,
                71 | 72 | 74 => 4,
                _ => 8,
            };
            let r = fast_range(vm, buf, offset, size)?;
            let src = vm.heap.buffer(buf).get(r)?;
            let mut b = [0u8; 8];
            b.get_mut(..size)?.copy_from_slice(src);
            let val = match id {
                65 => Value::Number(f64::from(b[0] as i8)),
                66 => Value::Number(f64::from(b[0])),
                68 => Value::Number(f64::from(i16::from_le_bytes([b[0], b[1]]))),
                69 => Value::Number(f64::from(u16::from_le_bytes([b[0], b[1]]))),
                71 => Value::Number(f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
                72 => Value::Number(f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
                74 => Value::Number(f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
                76 => Value::Number(f64::from_le_bytes(b)),
                _ => Value::Integer(i64::from_le_bytes(b)),
            };
            vm.set(ra, val);
            Some(1)
        }
        67 | 70 | 73 | 75 | 77 | 132 => {
            if nparams < 3 || nresults > 0 {
                return None;
            }
            let mut b = [0u8; 8];
            let size = match (id, a2) {
                (67, Value::Number(x)) => {
                    b[0] = crate::libs::bit32::num2unsigned(x) as u8;
                    1
                }
                (70, Value::Number(x)) => {
                    let s = (crate::libs::bit32::num2unsigned(x) as u16).to_le_bytes();
                    b[0] = s[0];
                    b[1] = s[1];
                    2
                }
                (73, Value::Number(x)) => {
                    let s = crate::libs::bit32::num2unsigned(x).to_le_bytes();
                    b[..4].copy_from_slice(&s);
                    4
                }
                (75, Value::Number(x)) => {
                    let s = (x as f32).to_le_bytes();
                    b[..4].copy_from_slice(&s);
                    4
                }
                (77, Value::Number(x)) => {
                    b = x.to_le_bytes();
                    8
                }
                (132, Value::Integer(i)) => {
                    b = i.to_le_bytes();
                    8
                }
                _ => return None,
            };
            let r = fast_range(vm, buf, offset, size)?;
            vm.heap
                .buffer_mut(buf)
                .get_mut(r)?
                .copy_from_slice(b.get(..size)?);
            Some(0)
        }
        _ => None,
    }
}

fn readstring(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let offset = vm.check_integer(args, 2)?;
    let size = vm.check_integer(args, 3)?;
    if size < 0 {
        return Err(vm.arg_error(3, "size"));
    }
    let len = vm.heap.buffer(id).len();
    let r = range(vm, offset, len, size.unsigned_abs() as usize)?;
    let s = vm.heap.intern_buffer_slice(id, Some(r))?;
    vm.ret(&[Value::String(s)])
}

fn writestring(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let offset = vm.check_integer(args, 2)?;
    let s = vm.check_string(args, 3)?;
    let size = vm.heap.str_bytes(s).len();
    let count = vm.opt_integer(args, 4, size as i32)?;
    if count < 0 {
        return Err(vm.arg_error(4, "count"));
    }
    let count = count.unsigned_abs() as usize;
    if count > size {
        return Err(vm.lib_error("string length overflow"));
    }
    let len = vm.heap.buffer(id).len();
    let r = range(vm, offset, len, count)?;
    let bytes = vm.heap.str_rc(s);
    if let (Some(dst), Some(src)) = (vm.heap.buffer_mut(id).get_mut(r), bytes.get(..count)) {
        dst.copy_from_slice(src);
    }
    Ok(0)
}

fn copy(vm: &mut Core, args: Args) -> VmResult<usize> {
    let target = vm.check_buffer_arg(args, 1)?;
    let toffset = vm.check_integer(args, 2)?;
    let source = vm.check_buffer_arg(args, 3)?;
    let soffset = vm.opt_integer(args, 4, 0)?;
    let slen = vm.heap.buffer(source).len();
    let size = vm.opt_integer(args, 5, (slen as i32).wrapping_sub(soffset))?;
    if size < 0 {
        return Err(vm.lib_error("buffer access out of bounds"));
    }
    let size = size.unsigned_abs() as usize;
    let src = range(vm, soffset, slen, size)?;
    let tlen = vm.heap.buffer(target).len();
    let dst = range(vm, toffset, tlen, size)?;
    vm.heap.copy_buffer(source, src, target, dst.start);
    Ok(0)
}

fn fill(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let offset = vm.check_integer(args, 2)?;
    let value = vm.check_unsigned(args, 3)?;
    let len = vm.heap.buffer(id).len();
    let size = vm.opt_integer(args, 4, (len as i32).wrapping_sub(offset))?;
    if size < 0 {
        return Err(vm.lib_error("buffer access out of bounds"));
    }
    let r = range(vm, offset, len, size.unsigned_abs() as usize)?;
    if let Some(dst) = vm.heap.buffer_mut(id).get_mut(r) {
        dst.fill(value as u8);
    }
    Ok(0)
}

/// The checks `readbits` and `writebits` share (C++'s order); returns the
/// bit offset, the bit count and the byte range holding the bits.
fn bits_check(
    vm: &mut Core,
    id: BufId,
    bitoffset: i64,
    bitcount: i32,
) -> VmResult<(u64, u32, std::ops::Range<usize>)> {
    if bitoffset < 0 {
        return Err(vm.lib_error("buffer access out of bounds"));
    }
    if bitcount.unsigned_abs() > 32 || bitcount < 0 {
        return Err(vm.lib_error("bit count is out of range of [0; 32]"));
    }
    let bitoffset = bitoffset.unsigned_abs();
    let bitcount = bitcount.unsigned_abs();
    let len = vm.heap.buffer(id).len() as u64;
    if bitoffset.saturating_add(u64::from(bitcount)) > len.saturating_mul(8) {
        return Err(vm.lib_error("buffer access out of bounds"));
    }
    let start = bitoffset / 8;
    let end = bitoffset
        .saturating_add(u64::from(bitcount))
        .saturating_add(7)
        / 8;
    Ok((bitoffset, bitcount, start as usize..end as usize))
}

/// Little-endian bytes as a `u64` (at most five of them).
fn load_le(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0u64, |acc, &b| (acc << 8) | u64::from(b))
}

fn readbits(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let bitoffset = vm.check_number(args, 2)? as i64;
    let bitcount = vm.check_integer(args, 3)?;
    let (bitoffset, bitcount, r) = bits_check(vm, id, bitoffset, bitcount)?;
    let data = load_le(vm.heap.buffer(id).get(r).unwrap_or_default());
    let mask = (1u64 << bitcount).wrapping_sub(1);
    let result = ((data >> (bitoffset & 7)) & mask) as u32;
    vm.ret(&[Value::Number(f64::from(result))])
}

fn writebits(vm: &mut Core, args: Args) -> VmResult<usize> {
    let id = vm.check_buffer_arg(args, 1)?;
    let bitoffset = vm.check_number(args, 2)? as i64;
    let bitcount = vm.check_integer(args, 3)?;
    let value = vm.check_unsigned(args, 4)?;
    let (bitoffset, bitcount, r) = bits_check(vm, id, bitoffset, bitcount)?;
    let Some(dst) = vm.heap.buffer_mut(id).get_mut(r) else {
        return Ok(0);
    };
    let sub = bitoffset & 7;
    let mask = (1u64 << bitcount).wrapping_sub(1) << sub;
    let data = (load_le(dst) & !mask) | ((u64::from(value) << sub) & mask);
    for (i, byte) in dst.iter_mut().enumerate() {
        *byte = (data >> (i.saturating_mul(8))) as u8;
    }
    Ok(0)
}

pub(crate) fn open(vm: &mut Core) -> VmResult<()> {
    let functions: &[(&str, NativeFn)] = &[
        ("create", plain(create)),
        ("fromstring", plain(fromstring)),
        ("tostring", plain(tostring)),
        ("readi8", plain(readi8)),
        ("readu8", plain(readu8)),
        ("readi16", plain(readi16)),
        ("readu16", plain(readu16)),
        ("readi32", plain(readi32)),
        ("readu32", plain(readu32)),
        ("readf32", plain(readf32)),
        ("readf64", plain(readf64)),
        ("writei8", plain(writeu8)),
        ("writeu8", plain(writeu8)),
        ("writei16", plain(writeu16)),
        ("writeu16", plain(writeu16)),
        ("writei32", plain(writeu32)),
        ("writeu32", plain(writeu32)),
        ("writef32", plain(writef32)),
        ("writef64", plain(writef64)),
        ("readstring", plain(readstring)),
        ("writestring", plain(writestring)),
        ("len", plain(len)),
        ("copy", plain(copy)),
        ("fill", plain(fill)),
        ("readbits", plain(readbits)),
        ("writebits", plain(writebits)),
        ("readinteger", plain(readinteger)),
        ("writeinteger", plain(writeinteger)),
    ];
    vm.open_lib("buffer", functions)?;
    Ok(())
}
