//! The bytecode loader (C++ `luau_load`, `VM/src/lvmload.cpp`).
//!
//! Every read is checked; a short or malformed chunk is a
//! [`LoadError::Malformed`], never a panic. Each prototype is verified
//! (`verify.rs`) as soon as it is parsed, before any closure over it can
//! exist, so the interpreter only ever sees verified code.
//!
//! Loading never runs Lua code and never collects. Objects it creates
//! (constant tables, `DUPCLOSURE` closures, interned strings) are reachable
//! from the prototypes, and the prototypes from the returned closure, which
//! the caller roots on the stack before the next safepoint.

use super::tag::{
    CONSTANT_BOOLEAN, CONSTANT_CLASS_SHAPE, CONSTANT_CLOSURE, CONSTANT_IMPORT, CONSTANT_INTEGER,
    CONSTANT_NIL, CONSTANT_NUMBER, CONSTANT_STRING, CONSTANT_TABLE, CONSTANT_TABLE_WITH_CONSTANTS,
    CONSTANT_VECTOR, CONSTANT_VECTORD, FEEDBACK_CALL_TARGET, TYPE_VERSION_MAX, TYPE_VERSION_MIN,
};
use super::verify::verify;
use super::{LineInfo, Proto, VERSION_MAX, VERSION_MIN};
use crate::error::{Error, ErrorKind, LoadError};
use crate::heap::{Function, LuaClosure, MEMORY_ERROR_MESSAGE, Upvals};
use crate::table::TableError;
use crate::value::{FnId, ProtoId, StrId, TableId, Value};
use crate::vm::Core;

#[cold]
#[inline(never)]
fn malformed(what: &str) -> Error {
    Error::Load(LoadError::Malformed(what.to_owned()))
}

#[cold]
#[inline(never)]
fn unsupported(what: &str) -> Error {
    Error::Load(LoadError::Unsupported(what.to_owned()))
}

#[cold]
#[inline(never)]
fn memory(vm: &Core) -> Error {
    Error::Lua {
        kind: ErrorKind::Memory,
        message: vm.heap.str_bytes(MEMORY_ERROR_MESSAGE).to_vec(),
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    error: Option<Error>,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            error: None,
        }
    }

    #[cold]
    #[inline(never)]
    fn fail(&mut self, error: Error) {
        self.error = Some(error);
    }

    #[cold]
    #[inline(never)]
    fn fail_malformed(&mut self, what: &str) {
        self.error = Some(malformed(what));
    }

    #[cold]
    #[inline(never)]
    fn fail_unsupported(&mut self, what: &str) {
        self.error = Some(unsupported(what));
    }

    #[cold]
    #[inline(never)]
    fn fail_memory(&mut self, vm: &Core) {
        self.error = Some(memory(vm));
    }

    #[cold]
    #[inline(never)]
    fn take_error(&mut self) -> Error {
        self.error
            .take()
            .unwrap_or_else(|| malformed("malformed bytecode"))
    }

    fn u8(&mut self) -> Result<u8, ()> {
        let Some(&byte) = self.data.get(self.pos) else {
            self.fail_malformed("unexpected end of chunk");
            return Err(());
        };
        self.pos = self.pos.saturating_add(1);
        Ok(byte)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], ()> {
        let Some(end) = self.pos.checked_add(n) else {
            self.fail_malformed("length overflow");
            return Err(());
        };
        let Some(slice) = self.data.get(self.pos..end) else {
            self.fail_malformed("unexpected end of chunk");
            return Err(());
        };
        self.pos = end;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ()> {
        let slice = self.bytes(N)?;
        match <[u8; N]>::try_from(slice) {
            Ok(arr) => Ok(arr),
            Err(_) => {
                self.fail_malformed("unexpected end of chunk");
                Err(())
            }
        }
    }

    fn u32(&mut self) -> Result<u32, ()> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, ()> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, ()> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Result<f64, ()> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    fn varint(&mut self) -> Result<u32, ()> {
        let mut result: u32 = 0;
        let mut shift: u32 = 0;
        loop {
            let byte = self.u8()?;
            if shift >= 32 {
                self.fail_malformed("varint overflow");
                return Err(());
            }
            result |= u32::from(byte & 127).checked_shl(shift).unwrap_or(0);
            shift = shift.saturating_add(7);
            if byte & 128 == 0 {
                return Ok(result);
            }
        }
    }

    /// A 64-bit varint (`readVarInt64`). Bits shifted past 64 are dropped,
    /// as upstream's shift drops them; more than ten bytes is malformed.
    fn varint64(&mut self) -> Result<u64, ()> {
        let mut result: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let byte = self.u8()?;
            if shift >= 70 {
                self.fail_malformed("varint overflow");
                return Err(());
            }
            result |= u64::from(byte & 127).checked_shl(shift).unwrap_or(0);
            shift = shift.saturating_add(7);
            if byte & 128 == 0 {
                return Ok(result);
            }
        }
    }

    fn count(&mut self) -> Result<usize, ()> {
        let n = self.varint()?;
        let Ok(n) = usize::try_from(n) else {
            self.fail_malformed("count overflow");
            return Err(());
        };
        // A count can never exceed the bytes left; this bounds every
        // allocation sized from the chunk by the chunk's own size.
        if n > self.data.len().saturating_sub(self.pos) {
            self.fail_malformed("count larger than the chunk");
            return Err(());
        }
        Ok(n)
    }

    /// A string-table reference: 0 is none, `i` is the `i`-th string.
    fn read_string(&mut self, strings: &[StrId]) -> Result<Option<StrId>, ()> {
        let index = self.varint()? as usize;
        if index == 0 {
            return Ok(None);
        }
        match strings.get(index.saturating_sub(1)).copied() {
            Some(id) => Ok(Some(id)),
            None => {
                self.fail_malformed("string index out of range");
                Err(())
            }
        }
    }

    /// An empty vector with room for `n` elements, refused with the memory error
    /// when they would pass the budget: the counts come from the chunk, and the
    /// decoded buffers can be several times its size.
    fn reserve<T>(&mut self, vm: &Core, n: usize) -> Result<Vec<T>, ()> {
        if vm
            .heap
            .check_alloc(n.saturating_mul(std::mem::size_of::<T>()))
            .is_err()
        {
            self.fail_memory(vm);
            return Err(());
        }
        Ok(Vec::with_capacity(n))
    }

    /// A store into a table constant being built: a memory error if the
    /// budget refuses it, a malformed-bytecode error for a bad key.
    fn template_set(
        &mut self,
        vm: &mut Core,
        table: TableId,
        key: Value,
        value: Value,
    ) -> Result<(), ()> {
        match vm.heap.table_set(table, key, value) {
            Ok(()) => Ok(()),
            Err(TableError::Memory) => {
                self.fail_memory(vm);
                Err(())
            }
            Err(_) => {
                self.fail_malformed("bad table template key");
                Err(())
            }
        }
    }
}

#[cold]
#[inline(never)]
fn prefix_proto_error(index: usize, error: Error) -> Error {
    match error {
        Error::Load(LoadError::Malformed(message)) => {
            Error::Load(LoadError::Malformed(format!("proto {index}: {message}")))
        }
        other => other,
    }
}

/// Loads a chunk and returns the main closure, whose environment is `env`.
pub(crate) fn load(
    vm: &mut Core,
    chunk_name: &[u8],
    data: &[u8],
    env: TableId,
) -> Result<FnId, Error> {
    let limit = vm.limits.max_bytecode_bytes;
    if data.len() > limit {
        return Err(Error::Load(LoadError::TooLarge {
            size: data.len(),
            limit,
        }));
    }
    let mut r = Reader::new(data);
    load_inner(vm, chunk_name, data, env, &mut r).map_err(|()| r.take_error())
}

fn load_inner(
    vm: &mut Core,
    chunk_name: &[u8],
    data: &[u8],
    env: TableId,
    r: &mut Reader<'_>,
) -> Result<FnId, ()> {
    let version = r.u8()?;
    if version == 0 {
        let message = String::from_utf8_lossy(data.get(1..).unwrap_or_default()).into_owned();
        r.fail(Error::Load(LoadError::CompileError(message)));
        return Err(());
    }
    if !(VERSION_MIN..=VERSION_MAX).contains(&version) {
        r.fail(Error::Load(LoadError::UnsupportedVersion(version)));
        return Err(());
    }
    let types_version = if version >= 4 { r.u8()? } else { 0 };
    if version >= 4 && !(TYPE_VERSION_MIN..=TYPE_VERSION_MAX).contains(&types_version) {
        r.fail(Error::Load(LoadError::UnsupportedTypesVersion(
            types_version,
        )));
        return Err(());
    }

    let Ok(source) = vm.heap.intern(chunk_name) else {
        r.fail_memory(vm);
        return Err(());
    };

    let string_count = r.count()?;
    let mut strings = r.reserve(vm, string_count)?;
    for _ in 0..string_count {
        let len = r.count()?;
        let bytes = r.bytes(len)?;
        let Ok(id) = vm.heap.intern(bytes) else {
            r.fail_memory(vm);
            return Err(());
        };
        strings.push(id);
    }

    // Userdata type names (type-info version 3); the remapping only
    // affects type info, which this VM does not use.
    if types_version == 3 {
        let mut index = r.u8()?;
        while index != 0 {
            r.read_string(&strings)?;
            index = r.u8()?;
        }
    }

    let proto_count = r.count()?;
    let mut protos: Vec<ProtoId> = r.reserve(vm, proto_count)?;
    for index in 0..proto_count {
        let proto = match read_proto(
            vm,
            r,
            version,
            types_version,
            &strings,
            &protos,
            env,
            source,
        ) {
            Ok(proto) => proto,
            Err(()) => {
                let err = r.take_error();
                r.fail(prefix_proto_error(index, err));
                return Err(());
            }
        };
        let Ok(id) = vm.heap.new_proto(proto) else {
            r.fail_memory(vm);
            return Err(());
        };
        protos.push(id);
    }

    let main = r.varint()? as usize;
    let Some(&main_id) = protos.get(main) else {
        r.fail_malformed("main proto out of range");
        return Err(());
    };
    if vm.heap.proto(main_id).nups != 0 {
        r.fail_malformed("main proto has upvalues");
        return Err(());
    }
    if r.pos != data.len() {
        r.fail_malformed("trailing bytes after the chunk");
        return Err(());
    }
    let closure = LuaClosure {
        proto_id: main_id,
        env,
        upvals: Upvals::default(),
    };
    match vm.heap.new_function(Function::Lua(closure)) {
        Ok(id) => Ok(id),
        Err(_) => {
            r.fail_memory(vm);
            Err(())
        }
    }
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn read_proto(
    vm: &mut Core,
    r: &mut Reader<'_>,
    version: u8,
    types_version: u8,
    strings: &[StrId],
    loaded: &[ProtoId],
    env: TableId,
    source: StrId,
) -> Result<Proto, ()> {
    let maxstacksize = r.u8()?;
    let numparams = r.u8()?;
    let nups = r.u8()?;
    let is_vararg = r.u8()? != 0;
    if version >= 4 {
        let _flags = r.u8()?;
        if types_version >= 1 {
            let typesize = r.count()?;
            r.bytes(typesize)?;
        }
    }

    let sizecode = r.count()?;
    let mut code = r.reserve(vm, sizecode)?;
    for _ in 0..sizecode {
        code.push(r.u32()?);
    }

    let sizek = r.count()?;
    let mut k: Vec<Value> = r.reserve(vm, sizek)?;
    for _ in 0..sizek {
        let tag = r.u8()?;
        let value = match tag {
            CONSTANT_NIL => Value::Nil,
            CONSTANT_BOOLEAN => Value::Boolean(r.u8()? != 0),
            CONSTANT_NUMBER => Value::Number(r.f64()?),
            CONSTANT_STRING => match r.read_string(strings)? {
                Some(id) => Value::String(id),
                None => {
                    r.fail_malformed("string constant without a string");
                    return Err(());
                }
            },
            CONSTANT_IMPORT => {
                let id = r.u32()?;
                resolve_import(r, vm, env, &k, id)?
            }
            CONSTANT_TABLE => {
                let keys = r.count()?;
                // Charged before it is built (`Heap::new_table`).
                let Ok(table) = vm.heap.new_table(0, keys) else {
                    r.fail_memory(vm);
                    return Err(());
                };
                for _ in 0..keys {
                    let key_idx = r.varint()? as usize;
                    let Some(&key) = k.get(key_idx) else {
                        r.fail_malformed("table key out of range");
                        return Err(());
                    };
                    r.template_set(vm, table, key, Value::Number(0.0))?;
                }
                Value::Table(table)
            }
            CONSTANT_TABLE_WITH_CONSTANTS => {
                let keys = r.count()?;
                // Charged before it is built (`Heap::new_table`).
                let Ok(table) = vm.heap.new_table(0, keys) else {
                    r.fail_memory(vm);
                    return Err(());
                };
                let mut nil_keys = Vec::new();
                for _ in 0..keys {
                    let key_idx = r.varint()? as usize;
                    let Some(&key) = k.get(key_idx) else {
                        r.fail_malformed("table key out of range");
                        return Err(());
                    };
                    let constant = r.i32()?;
                    let mut value = Value::Number(0.0);
                    if let Ok(constant) = usize::try_from(constant) {
                        let Some(&c) = k.get(constant) else {
                            r.fail_malformed("table value out of range");
                            return Err(());
                        };
                        if c.is_nil() {
                            nil_keys.push(key);
                        } else {
                            value = c;
                        }
                    }
                    r.template_set(vm, table, key, value)?;
                }
                for key in nil_keys {
                    r.template_set(vm, table, key, Value::Nil)?;
                }
                Value::Table(table)
            }
            CONSTANT_CLOSURE => {
                let fid = r.varint()? as usize;
                let Some(&proto_id) = loaded.get(fid) else {
                    r.fail_malformed("closure constant names a later proto");
                    return Err(());
                };
                let nups = vm.heap.proto(proto_id).nups;
                let closure = LuaClosure {
                    proto_id,
                    env,
                    upvals: Upvals::preload(nups),
                };
                let Ok(fn_id) = vm.heap.new_function(Function::Lua(closure)) else {
                    r.fail_memory(vm);
                    return Err(());
                };
                Value::Function(fn_id)
            }
            CONSTANT_VECTOR => {
                let x = r.f32()?;
                let y = r.f32()?;
                let z = r.f32()?;
                let _w = r.f32()?;
                Value::Vector([x, y, z])
            }
            CONSTANT_INTEGER => {
                // A sign byte, then the magnitude as a 64-bit varint
                // (`loadsafe`'s `LBC_CONSTANT_INTEGER`).
                let negative = r.u8()? != 0;
                let magnitude = r.varint64()?;
                let value = if negative {
                    (!magnitude).wrapping_add(1)
                } else {
                    magnitude
                };
                Value::Integer(value as i64)
            }
            CONSTANT_CLASS_SHAPE => {
                r.fail_unsupported("class shape constants (user-defined classes)");
                return Err(());
            }
            CONSTANT_VECTORD => {
                r.fail_unsupported("double-precision vector constants (bytecode v13)");
                return Err(());
            }
            other => {
                r.fail_malformed(&format!("unknown constant kind {other}"));
                return Err(());
            }
        };
        k.push(value);
    }

    let sizep = r.count()?;
    let mut children = r.reserve(vm, sizep)?;
    let mut child_nups = r.reserve(vm, sizep)?;
    for _ in 0..sizep {
        let fid = r.varint()? as usize;
        let Some(&id) = loaded.get(fid) else {
            r.fail_malformed("child proto out of range");
            return Err(());
        };
        children.push(id);
        child_nups.push(vm.heap.proto(id).nups);
    }

    let linedefined = r.varint()?;
    let debugname = r.read_string(strings)?;

    let lineinfo = if r.u8()? != 0 {
        let gaplog2 = u32::from(r.u8()?);
        if gaplog2 >= 32 {
            r.fail_malformed("line gap too large");
            return Err(());
        }
        let intervals = match sizecode.checked_sub(1) {
            Some(last) => last.checked_shr(gaplog2).unwrap_or(0).saturating_add(1),
            None => 0,
        };
        let mut offsets = r.reserve(vm, sizecode)?;
        let mut last: u8 = 0;
        for _ in 0..sizecode {
            last = last.wrapping_add(r.u8()?);
            offsets.push(last);
        }
        let mut bases = r.reserve(vm, intervals)?;
        let mut line: i32 = 0;
        for _ in 0..intervals {
            line = line.wrapping_add(r.i32()?);
            bases.push(line);
        }
        Some(LineInfo {
            gaplog2,
            offsets: offsets.into(),
            bases: bases.into(),
        })
    } else {
        None
    };

    if r.u8()? != 0 {
        // Local and upvalue names: the debug library (lane 5) reads them;
        // lane 1 only checks they are well formed.
        let locals = r.count()?;
        for _ in 0..locals {
            r.read_string(strings)?;
            r.varint()?;
            r.varint()?;
            r.u8()?;
        }
        let upvalues = r.count()?;
        if upvalues != usize::from(nups) {
            r.fail_malformed("upvalue name count differs from nups");
            return Err(());
        }
        for _ in 0..upvalues {
            r.read_string(strings)?;
        }
    }

    if version >= 11 {
        let feedback = r.count()?;
        for _ in 0..feedback {
            let kind = r.u8()?;
            if kind != FEEDBACK_CALL_TARGET {
                r.fail_malformed("unknown feedback slot kind");
                return Err(());
            }
            r.varint()?;
        }
    }

    let mut ic: Vec<std::sync::atomic::AtomicU16> = r.reserve(vm, code.len())?;
    ic.resize_with(code.len(), || {
        std::sync::atomic::AtomicU16::new(super::IC_UNSET)
    });
    let proto = Proto {
        code: code.into(),
        ic: ic.into(),
        k: k.into(),
        cold: Some(Box::new(super::ProtoCold {
            children: children.into(),
            source: Some(source),
            debugname,
            linedefined,
            lineinfo,
        })),
        maxstacksize,
        numparams,
        nups,
        is_vararg,
    };
    if let Err(err) = verify(&proto, &child_nups, &vm.heap) {
        r.fail(err);
        return Err(());
    }
    Ok(proto)
}

/// C++ `resolveImportSafe`: resolves an import path at load time when the
/// environment is safe, or leaves it nil for `GETIMPORT` to resolve at run
/// time. C++ runs a protected `gettable` per step; this walks raw gets and
/// `__index` tables only, and leaves the constant nil if it meets an
/// `__index` function, which `GETIMPORT` then calls at run time.
fn resolve_import(
    r: &mut Reader<'_>,
    vm: &Core,
    env: TableId,
    k: &[Value],
    id: u32,
) -> Result<Value, ()> {
    let count = id >> 30;
    if count == 0 {
        r.fail_malformed("import has zero path segments");
        return Err(());
    }
    let ids = [(id >> 20) & 1023, (id >> 10) & 1023, id & 1023];
    for &key in ids.iter().take(count as usize) {
        if k.get(key as usize).is_none() {
            r.fail_malformed("import names a later constant");
            return Err(());
        }
    }
    if !vm.heap.table(env).safeenv {
        return Ok(Value::Nil);
    }
    let mut current = Value::Table(env);
    for &key in ids.iter().take(count as usize) {
        let key = k.get(key as usize).copied().unwrap_or_default();
        current = match vm.raw_index_chain(current, key) {
            Some(v) => v,
            None => return Ok(Value::Nil),
        };
    }
    Ok(current)
}
