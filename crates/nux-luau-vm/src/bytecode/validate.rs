//! Standalone structural bytecode validator for [`crate`].
//!
//! Validates a Luau bytecode chunk without allocating a VM heap, using the
//! exact version bounds, tags, and opcodes admitted by [`super::load`] and
//! [`super::verify`]. Hosts, compilers, and publishers call
//! [`validate_bytecode`] before admitting bytecode.

use std::{error::Error, fmt};

use super::{
    Opcode, VERSION_MAX, VERSION_MIN, insn_a, insn_b, insn_d, insn_op, op, tag,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytecodeValidationError {
    message: String,
}

impl BytecodeValidationError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for BytecodeValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for BytecodeValidationError {}

/// Static summary collected during structural bytecode validation with zero VM
/// allocation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BytecodeModuleSummary {
    /// True iff the main prototype unconditionally constructs and returns a
    /// zero-upvalue closure with no global reads, calls, or side effects
    /// (e.g. `return function(scene) ... end`).
    pub main_returns_pure_closure: bool,
    /// True iff any prototype reads a Scene3D-exclusive global (`Quat` or
    /// `Mesh3D`) via `GETIMPORT` or `GETGLOBAL`.
    pub references_scene3d_globals: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConstantKind<'a> {
    Nil,
    Boolean,
    Number,
    String(&'a [u8]),
    Import,
    Table,
    Closure(u8),
    Vector,
    Integer,
}

fn unsupported_version_note(version: u8) -> &'static str {
    match version {
        12 => " (v12, the cost model, is not run by the safe Luau VM)",
        13 => " (v13, double-precision vector constants, is not run by the safe Luau VM)",
        _ => "",
    }
}

/// Validates a Luau bytecode chunk structurally against the versions, constant
/// tags, and opcode set admitted by this VM.
pub fn validate_bytecode(bytecode: &[u8]) -> Result<(), BytecodeValidationError> {
    validate_bytecode_summary(bytecode).map(|_| ())
}

/// Validates a Luau bytecode chunk structurally and returns a static module
/// summary without allocating a VM heap.
pub fn validate_bytecode_summary(
    bytecode: &[u8],
) -> Result<BytecodeModuleSummary, BytecodeValidationError> {
    let mut cursor = Cursor::new(bytecode);
    let version = cursor.read_u8("bytecode version")?;

    if version == 0 {
        return Err(BytecodeValidationError::new(
            "bytecode version 0 contains compiler diagnostics, not executable bytecode",
        ));
    }

    if !(VERSION_MIN..=VERSION_MAX).contains(&version) {
        return Err(BytecodeValidationError::new(format!(
            "bytecode version {version} is outside supported range {VERSION_MIN}..={VERSION_MAX}{}",
            unsupported_version_note(version)
        )));
    }

    let mut types_version = 0;
    if version >= 4 {
        types_version = cursor.read_u8("bytecode type version")?;
        let min_type_version = tag::TYPE_VERSION_MIN;
        let max_type_version = tag::TYPE_VERSION_MAX;
        if !(min_type_version..=max_type_version).contains(&types_version) {
            return Err(BytecodeValidationError::new(format!(
                "bytecode type version {types_version} is outside supported range {min_type_version}..={max_type_version}"
            )));
        }
    }

    let string_count = cursor.read_count("string count", 1)?;
    let mut strings = Vec::with_capacity(string_count);
    for _ in 0..string_count {
        let length = cursor.read_count("string length", 1)?;
        let bytes = cursor.take(length, "string bytes")?;
        strings.push(bytes);
    }

    if types_version == 3 {
        loop {
            let index = cursor.read_u8("userdata type remap index")?;
            if index == 0 {
                break;
            }
            cursor.read_string_id(string_count, "userdata type remap name", true)?;
        }
    }

    let proto_count = cursor.read_count("proto count", 1)?;
    if proto_count == 0 {
        return Err(BytecodeValidationError::new(
            "proto table is empty; main proto would be out of bounds",
        ));
    }

    let mut proto_nups = Vec::with_capacity(proto_count);
    let mut proto_pure_closure = Vec::with_capacity(proto_count);
    let mut references_scene3d_globals = false;
    for proto_index in 0..proto_count {
        let info = validate_proto(
            &mut cursor,
            version,
            types_version,
            &strings,
            &proto_nups,
            proto_count,
            proto_index,
        )?;
        proto_nups.push(info.nups);
        proto_pure_closure.push(info.returns_pure_closure);
        references_scene3d_globals |= info.references_scene3d_globals;
    }

    let main_id = cursor.read_count("main proto id", 0)?;
    let Some(&main_nups) = proto_nups.get(main_id) else {
        return Err(BytecodeValidationError::new(format!(
            "main proto id {main_id} out of bounds for {proto_count} protos"
        )));
    };
    if main_nups != 0 {
        return Err(BytecodeValidationError::new(format!(
            "main proto {main_id} has {main_nups} upvalues"
        )));
    }
    if cursor.remaining() != 0 {
        return Err(BytecodeValidationError::new(format!(
            "trailing {} bytes after main proto id",
            cursor.remaining()
        )));
    }

    Ok(BytecodeModuleSummary {
        main_returns_pure_closure: proto_pure_closure.get(main_id).copied().unwrap_or(false),
        references_scene3d_globals,
    })
}

struct ValidatedProtoInfo {
    nups: u8,
    returns_pure_closure: bool,
    references_scene3d_globals: bool,
}

fn validate_proto<'a>(
    cursor: &mut Cursor<'a>,
    version: u8,
    types_version: u8,
    strings: &[&'a [u8]],
    proto_nups: &[u8],
    proto_count: usize,
    proto_index: usize,
) -> Result<ValidatedProtoInfo, BytecodeValidationError> {
    let string_count = strings.len();
    let max_stack_size = cursor.read_u8("proto maxstacksize")?;
    let num_params = cursor.read_u8("proto numparams")?;
    let nups = cursor.read_u8("proto nups")?;
    cursor.read_u8("proto is_vararg")?;

    if num_params > max_stack_size {
        return Err(BytecodeValidationError::new(format!(
            "proto {proto_index} numparams {num_params} exceeds maxstacksize {max_stack_size}"
        )));
    }

    if version >= 4 {
        cursor.read_u8("proto flags")?;
        match types_version {
            1 => {
                let type_size = cursor.read_count("typeinfo size", 1)?;
                if type_size != 0 {
                    if type_size < 2 {
                        return Err(BytecodeValidationError::new(
                            "v1 typeinfo is too short for function header",
                        ));
                    }
                    let typeinfo = cursor.peek(type_size, "typeinfo bytes")?;
                    let expected = usize::from(num_params).saturating_add(2);
                    if type_size != expected {
                        return Err(BytecodeValidationError::new(format!(
                            "v1 typeinfo size {type_size} does not match numparams {num_params}"
                        )));
                    }
                    let header_matches = matches!(
                        typeinfo,
                        [kind, params, ..] if *kind == tag::TYPE_FUNCTION && *params == num_params
                    );
                    if !header_matches {
                        return Err(BytecodeValidationError::new(
                            "v1 typeinfo function header mismatch",
                        ));
                    }
                    cursor.skip(type_size, "typeinfo bytes")?;
                }
            }
            2 | 3 => {
                let type_size = cursor.read_count("typeinfo size", 1)?;
                cursor.skip(type_size, "typeinfo bytes")?;
            }
            _ => {}
        }
    }

    let size_code = cursor.read_count("instruction count", 4)?;
    let mut code = Vec::with_capacity(size_code);
    for _ in 0..size_code {
        code.push(cursor.read_u32("instruction")?);
    }

    let size_k = cursor.read_count("constant count", 1)?;
    let mut constants = Vec::with_capacity(size_k);
    for _ in 0..size_k {
        constants.push(validate_constant(
            cursor,
            strings,
            proto_nups,
            proto_count,
            proto_index,
            size_k,
            &constants,
        )?);
    }

    let references_scene3d_globals = validate_instruction_stream(&code, &constants)?;

    let size_p = cursor.read_count("child proto count", 1)?;
    let mut child_nups = Vec::with_capacity(size_p);
    for _ in 0..size_p {
        let fid = cursor.read_count("child proto id", 0)?;
        validate_prior_proto(fid, proto_count, proto_index, "child proto id")?;
        child_nups.push(proto_nups.get(fid).copied().unwrap_or(u8::MAX));
    }

    let returns_pure_closure =
        is_pure_closure_return(&code, max_stack_size, &constants, &child_nups);

    cursor.read_var_u32("line defined")?;
    cursor.read_string_id(string_count, "debug name", false)?;

    let lineinfo = cursor.read_u8("lineinfo flag")?;
    if lineinfo != 0 {
        let line_gap_log2 = cursor.read_u8("linegaplog2")?;
        if line_gap_log2 >= 32 {
            return Err(BytecodeValidationError::new(format!(
                "linegaplog2 {line_gap_log2} is too large"
            )));
        }
        let intervals = match size_code.checked_sub(1) {
            None => 0,
            Some(last_pc) => last_pc
                .checked_shr(u32::from(line_gap_log2))
                .ok_or_else(|| {
                    BytecodeValidationError::new(format!(
                        "linegaplog2 {line_gap_log2} is too large"
                    ))
                })?
                .checked_add(1)
                .ok_or_else(|| BytecodeValidationError::new("abslineinfo size overflow"))?,
        };
        cursor.skip(size_code, "lineinfo byte deltas")?;
        cursor.skip(
            intervals
                .checked_mul(4)
                .ok_or_else(|| BytecodeValidationError::new("abslineinfo size overflow"))?,
            "absolute lineinfo",
        )?;
    }

    let debuginfo = cursor.read_u8("debuginfo flag")?;
    if debuginfo != 0 {
        let size_locvars = cursor.read_count("local variable count", 1)?;
        for _ in 0..size_locvars {
            cursor.read_string_id(string_count, "local variable name", false)?;
            cursor.read_var_u32("local variable start pc")?;
            cursor.read_var_u32("local variable end pc")?;
            cursor.read_u8("local variable register")?;
        }

        let size_upvalues = cursor.read_count("upvalue name count", 1)?;
        if size_upvalues != usize::from(nups) {
            return Err(BytecodeValidationError::new(format!(
                "upvalue name count {size_upvalues} does not match nups {nups}"
            )));
        }
        for _ in 0..size_upvalues {
            cursor.read_string_id(string_count, "upvalue name", false)?;
        }
    }

    if version >= 11 {
        let feedback_slots = cursor.read_count("feedback slot count", 1)?;
        for _ in 0..feedback_slots {
            let slot_type = cursor.read_u8("feedback slot type")?;
            if slot_type != tag::FEEDBACK_CALL_TARGET {
                return Err(BytecodeValidationError::new(format!(
                    "unsupported feedback slot type {slot_type}"
                )));
            }
            cursor.read_var_u32("feedback call target pc")?;
        }
    }

    Ok(ValidatedProtoInfo {
        nups,
        returns_pure_closure,
        references_scene3d_globals,
    })
}

fn validate_constant<'a>(
    cursor: &mut Cursor<'a>,
    strings: &[&'a [u8]],
    proto_nups: &[u8],
    proto_count: usize,
    proto_index: usize,
    size_k: usize,
    previous_constants: &[ConstantKind<'a>],
) -> Result<ConstantKind<'a>, BytecodeValidationError> {
    let string_count = strings.len();
    let constant_tag = cursor.read_u8("constant tag")?;
    match constant_tag {
        tag::CONSTANT_NIL => Ok(ConstantKind::Nil),
        tag::CONSTANT_BOOLEAN => {
            cursor.read_u8("boolean constant")?;
            Ok(ConstantKind::Boolean)
        }
        tag::CONSTANT_NUMBER => {
            cursor.skip(8, "number constant")?;
            Ok(ConstantKind::Number)
        }
        tag::CONSTANT_VECTOR => {
            cursor.skip(16, "vector constant")?;
            Ok(ConstantKind::Vector)
        }
        tag::CONSTANT_STRING => {
            let sid = cursor.read_string_id(string_count, "string constant", true)?;
            let bytes = sid
                .checked_sub(1)
                .and_then(|idx| strings.get(idx).copied())
                .unwrap_or_default();
            Ok(ConstantKind::String(bytes))
        }
        tag::CONSTANT_IMPORT => {
            let id = cursor.read_u32("import constant")?;
            let count = (id >> 30) as usize;
            if count == 0 {
                return Err(BytecodeValidationError::new(
                    "import constant has zero path segments",
                ));
            }
            let ids = [
                ((id >> 20) & 1023) as usize,
                ((id >> 10) & 1023) as usize,
                (id & 1023) as usize,
            ];
            for &key in ids.iter().take(count) {
                if key >= previous_constants.len() {
                    return Err(BytecodeValidationError::new(format!(
                        "import constant key {key} is not a prior constant"
                    )));
                }
            }
            Ok(ConstantKind::Import)
        }
        tag::CONSTANT_TABLE => {
            let keys = cursor.read_count("table constant key count", 1)?;
            for _ in 0..keys {
                let key = cursor.read_count("table constant key", 0)?;
                validate_constant_index(key, previous_constants.len(), "table constant key")?;
            }
            Ok(ConstantKind::Table)
        }
        tag::CONSTANT_TABLE_WITH_CONSTANTS => {
            let keys = cursor.read_count("table-with-constants key count", 5)?;
            for _ in 0..keys {
                let key = cursor.read_count("table-with-constants key", 0)?;
                validate_constant_index(key, previous_constants.len(), "table-with-constants key")?;
                let constant_idx = cursor.read_i32("table-with-constants value")?;
                if let Ok(constant_idx) = usize::try_from(constant_idx) {
                    validate_constant_index(
                        constant_idx,
                        size_k.min(previous_constants.len()),
                        "table-with-constants value",
                    )?;
                }
            }
            Ok(ConstantKind::Table)
        }
        tag::CONSTANT_CLOSURE => {
            let fid = cursor.read_count("closure proto id", 0)?;
            validate_prior_proto(fid, proto_count, proto_index, "closure proto id")?;
            let nups = proto_nups.get(fid).copied().unwrap_or(u8::MAX);
            Ok(ConstantKind::Closure(nups))
        }
        tag::CONSTANT_CLASS_SHAPE => Err(BytecodeValidationError::new(
            "class shape constants (user-defined classes) are not supported",
        )),
        tag::CONSTANT_VECTORD => Err(BytecodeValidationError::new(
            "double-precision vector constants (bytecode v13) are not supported",
        )),
        tag::CONSTANT_INTEGER => {
            cursor.read_u8("integer constant sign")?;
            cursor.read_var_u64("integer constant magnitude")?;
            Ok(ConstantKind::Integer)
        }
        other => Err(BytecodeValidationError::new(format!(
            "unknown constant tag {other}"
        ))),
    }
}

fn is_scene3d_exclusive_global(name: &[u8]) -> bool {
    matches!(name, b"Quat" | b"Mesh3D")
}

fn is_pure_closure_return(
    code: &[u32],
    max_stack_size: u8,
    constants: &[ConstantKind<'_>],
    child_nups: &[u8],
) -> bool {
    let mut rest = code;
    while let Some(&word) = rest.first() {
        if matches!(insn_op(word), op::PREPVARARGS | op::NOP) {
            let Some((_, after)) = rest.split_first() else {
                return false;
            };
            rest = after;
        } else {
            break;
        }
    }
    let [create_insn, ret_insn] = *rest else {
        return false;
    };
    let target_reg = insn_a(create_insn);
    if target_reg >= max_stack_size {
        return false;
    }
    let creates_zero_upval_closure = match insn_op(create_insn) {
        op::DUPCLOSURE => usize::try_from(insn_d(create_insn))
            .ok()
            .and_then(|idx| constants.get(idx))
            .is_some_and(|kind| matches!(kind, ConstantKind::Closure(0))),
        op::NEWCLOSURE => usize::try_from(insn_d(create_insn))
            .ok()
            .and_then(|idx| child_nups.get(idx))
            .is_some_and(|&nups| nups == 0),
        _ => false,
    };
    creates_zero_upval_closure
        && insn_op(ret_insn) == op::RETURN
        && insn_a(ret_insn) == target_reg
        && insn_b(ret_insn) == 2
}

fn validate_instruction_stream(
    code: &[u32],
    constants: &[ConstantKind<'_>],
) -> Result<bool, BytecodeValidationError> {
    let mut references_scene3d_globals = false;
    let mut rest = code;
    let mut pc = 0usize;
    while let Some(&word) = rest.first() {
        let opcode_byte = (word & 0xff) as u8;
        let Some(opcode) = Opcode::new(opcode_byte) else {
            return Err(BytecodeValidationError::new(format!(
                "invalid opcode {opcode_byte} at instruction {pc}"
            )));
        };
        if matches!(
            opcode.number(),
            op::BREAK
                | op::NATIVECALL
                | op::GETUDATAKS
                | op::SETUDATAKS
                | op::NAMECALLUDATA
                | op::NEWCLASSMEMBER
                | op::NEWCLASS
                | op::CMPPROTO
        ) {
            return Err(BytecodeValidationError::new(format!(
                "unsupported opcode {opcode:?} at instruction {pc}"
            )));
        }
        let op_len = opcode.length();
        let Some((instruction, after)) = rest.split_at_checked(op_len) else {
            return Err(BytecodeValidationError::new(format!(
                "instruction {pc} ({opcode:?}) extends past code stream"
            )));
        };

        if matches!(
            opcode.number(),
            op::GETTABLEKS | op::SETTABLEKS | op::NAMECALL
        ) && let [_, aux, ..] = instruction
        {
            validate_string_constant_key(*aux as usize, constants)?;
        }
        if opcode.number() == op::GETGLOBAL
            && let [_, aux, ..] = instruction
            && let Some(ConstantKind::String(name)) = constants.get(*aux as usize)
            && is_scene3d_exclusive_global(name)
        {
            references_scene3d_globals = true;
        }
        if opcode.number() == op::GETIMPORT
            && let [_, aux, ..] = instruction
            && (*aux >> 30) >= 1
        {
            let root_key = ((*aux >> 20) & 1023) as usize;
            if let Some(ConstantKind::String(name)) = constants.get(root_key)
                && is_scene3d_exclusive_global(name)
            {
                references_scene3d_globals = true;
            }
        }
        if opcode.number() == op::FORGLOOP
            && let [_, aux, ..] = instruction
            && (*aux & 0x7fff_ff00) != 0
        {
            return Err(BytecodeValidationError::new(format!(
                "FORGLOOP at instruction {pc} sets reserved auxiliary bits"
            )));
        }

        rest = after;
        pc = pc.saturating_add(op_len);
    }
    Ok(references_scene3d_globals)
}

fn validate_string_constant_key(
    key: usize,
    constants: &[ConstantKind<'_>],
) -> Result<(), BytecodeValidationError> {
    validate_constant_index(key, constants.len(), "userdata direct-access key")?;
    if !matches!(constants.get(key), Some(ConstantKind::String(_))) {
        return Err(BytecodeValidationError::new(format!(
            "userdata direct-access key constant {key} is not a string"
        )));
    }
    Ok(())
}

fn validate_constant_index(
    index: usize,
    len: usize,
    what: &str,
) -> Result<(), BytecodeValidationError> {
    if index >= len {
        return Err(BytecodeValidationError::new(format!(
            "{what} {index} out of bounds for {len} constants"
        )));
    }
    Ok(())
}

fn validate_prior_proto(
    fid: usize,
    proto_count: usize,
    current_index: usize,
    what: &str,
) -> Result<(), BytecodeValidationError> {
    if fid >= proto_count {
        return Err(BytecodeValidationError::new(format!(
            "{what} {fid} out of bounds for {proto_count} protos"
        )));
    }
    if fid >= current_index {
        return Err(BytecodeValidationError::new(format!(
            "{what} {fid} is not loaded before proto {current_index}"
        )));
    }
    Ok(())
}

struct Cursor<'a> {
    data: &'a [u8],
    rest: &'a [u8],
}

const VAR_U32_SHIFTS: [u32; 5] = [0, 7, 14, 21, 28];
const VAR_U64_SHIFTS: [u32; 10] = [0, 7, 14, 21, 28, 35, 42, 49, 56, 63];

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, rest: data }
    }

    fn offset(&self) -> usize {
        self.data.len().saturating_sub(self.rest.len())
    }

    fn remaining(&self) -> usize {
        self.rest.len()
    }

    fn read_array<const N: usize>(
        &mut self,
        what: &str,
    ) -> Result<[u8; N], BytecodeValidationError> {
        let Some((bytes, rest)) = self.rest.split_first_chunk::<N>() else {
            return Err(self.eof(N, what));
        };
        self.rest = rest;
        Ok(*bytes)
    }

    fn read_u8(&mut self, what: &str) -> Result<u8, BytecodeValidationError> {
        let [byte] = self.read_array(what)?;
        Ok(byte)
    }

    fn read_u32(&mut self, what: &str) -> Result<u32, BytecodeValidationError> {
        Ok(u32::from_le_bytes(self.read_array(what)?))
    }

    fn read_i32(&mut self, what: &str) -> Result<i32, BytecodeValidationError> {
        Ok(i32::from_le_bytes(self.read_array(what)?))
    }

    fn read_var_u32(&mut self, what: &str) -> Result<u32, BytecodeValidationError> {
        let mut result = 0u32;
        for (byte_index, shift) in VAR_U32_SHIFTS.into_iter().enumerate() {
            let byte = self.read_u8(what)?;
            let payload = u32::from(byte & 0x7f);
            if byte_index == 4 && payload > 0x0f {
                return Err(BytecodeValidationError::new(format!(
                    "{what} varint overflows u32 at offset {}",
                    self.offset()
                )));
            }
            result |= payload.checked_shl(shift).unwrap_or(0);
            if byte & 0x80 == 0 {
                return Ok(result);
            }
        }
        Err(BytecodeValidationError::new(format!(
            "{what} varint exceeds 5 bytes at offset {}",
            self.offset()
        )))
    }

    fn read_var_u64(&mut self, what: &str) -> Result<u64, BytecodeValidationError> {
        let mut result = 0u64;
        for (byte_index, shift) in VAR_U64_SHIFTS.into_iter().enumerate() {
            let byte = self.read_u8(what)?;
            let payload = u64::from(byte & 0x7f);
            if byte_index == 9 && payload > 0x01 {
                return Err(BytecodeValidationError::new(format!(
                    "{what} varint overflows u64 at offset {}",
                    self.offset()
                )));
            }
            result |= payload.checked_shl(shift).unwrap_or(0);
            if byte & 0x80 == 0 {
                return Ok(result);
            }
        }
        Err(BytecodeValidationError::new(format!(
            "{what} varint exceeds 10 bytes at offset {}",
            self.offset()
        )))
    }

    fn read_count(
        &mut self,
        what: &str,
        min_width: usize,
    ) -> Result<usize, BytecodeValidationError> {
        let count = self.read_var_u32(what)?;
        let count = usize::try_from(count)
            .map_err(|_| BytecodeValidationError::new(format!("{what} does not fit in usize")))?;
        self.ensure_min_remaining(count, min_width, what)?;
        Ok(count)
    }

    fn read_string_id(
        &mut self,
        string_count: usize,
        what: &str,
        nonzero: bool,
    ) -> Result<usize, BytecodeValidationError> {
        let string_id = self.read_count(what, 0)?;
        if string_id == 0 {
            if nonzero {
                return Err(BytecodeValidationError::new(format!(
                    "{what} cannot be string id 0"
                )));
            }
            return Ok(0);
        }
        if string_id > string_count {
            return Err(BytecodeValidationError::new(format!(
                "{what} string id {string_id} out of bounds for {string_count} strings"
            )));
        }
        Ok(string_id)
    }

    fn ensure_min_remaining(
        &self,
        count: usize,
        min_width: usize,
        what: &str,
    ) -> Result<(), BytecodeValidationError> {
        let min_bytes = count.checked_mul(min_width).ok_or_else(|| {
            BytecodeValidationError::new(format!("{what} minimum byte count overflow"))
        })?;
        if min_bytes > self.remaining() {
            return Err(BytecodeValidationError::new(format!(
                "{what} count {count} requires at least {min_bytes} bytes, only {} remain",
                self.remaining()
            )));
        }
        Ok(())
    }

    fn eof(&self, len: usize, what: &str) -> BytecodeValidationError {
        BytecodeValidationError::new(format!(
            "unexpected EOF reading {what}: need {len} bytes at offset {}, only {} remain",
            self.offset(),
            self.remaining()
        ))
    }

    fn peek(&self, len: usize, what: &str) -> Result<&'a [u8], BytecodeValidationError> {
        self.rest.get(..len).ok_or_else(|| self.eof(len, what))
    }

    fn take(&mut self, len: usize, what: &str) -> Result<&'a [u8], BytecodeValidationError> {
        let Some((bytes, rest)) = self.rest.split_at_checked(len) else {
            return Err(self.eof(len, what));
        };
        self.rest = rest;
        Ok(bytes)
    }

    fn skip(&mut self, len: usize, what: &str) -> Result<(), BytecodeValidationError> {
        let _ = self.take(len, what)?;
        Ok(())
    }
}
