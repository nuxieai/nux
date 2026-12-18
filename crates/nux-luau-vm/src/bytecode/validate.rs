//! Standalone structural bytecode validator for [`crate`].
//!
//! Validates a Luau bytecode chunk without allocating a VM heap, using the
//! exact version bounds, tags, and opcodes admitted by [`super::load`] and
//! [`super::verify`]. Hosts, compilers, and publishers call
//! [`validate_bytecode`] before admitting bytecode.

use std::{error::Error, fmt};

use super::{
    VERSION_MAX, VERSION_MIN, insn_a, insn_b, insn_c, insn_d, insn_e, insn_op, op, tag,
};

/// Upper bound on temporary metadata allocations held by [`validate_bytecode_summary`]
/// (matching the default 32 MiB script VM memory cap).
const MAX_VALIDATE_SCRATCH_BYTES: usize = 32 * 1024 * 1024;

const CAPTURE_VAL: u8 = 0;
const CAPTURE_REF: u8 = 1;
const CAPTURE_UPVAL: u8 = 2;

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
    /// True iff the top-level main prototype unconditionally indexes a
    /// Scene3D-exclusive global (`Quat` or `Mesh3D`) in its straight-line entry
    /// block before any branch or call (proving `<canvas>` VM load would fail).
    pub main_requires_scene3d_at_load: bool,
    /// True iff any table template key or typed instruction operand reads a
    /// `CONSTANT_IMPORT` whose type/non-nil validity depends on the runtime
    /// environment (e.g. `math.pi` in `ADDK`).
    pub has_env_dependent_constants: bool,
    /// Conservative upper bound in bytes on the VM heap memory required by
    /// `Vm::load` for this chunk.
    pub estimated_load_heap_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StringTag {
    Other,
    Scene3dExclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConstantKind {
    Nil,
    Boolean,
    Number { is_nan: bool },
    String(StringTag),
    Import { is_scene3d_root: bool },
    Table,
    Closure(u8),
    Vector { has_nan: bool },
    Integer,
}

struct ScratchBudget {
    used: usize,
    limit: usize,
}

impl ScratchBudget {
    fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    fn reserve_vec<T>(
        &mut self,
        count: usize,
        what: &str,
    ) -> Result<(Vec<T>, usize), BytecodeValidationError> {
        let bytes = count.checked_mul(std::mem::size_of::<T>()).ok_or_else(|| {
            BytecodeValidationError::new(format!("{what} scratch allocation size overflow"))
        })?;
        let next = self.used.checked_add(bytes).ok_or_else(|| {
            BytecodeValidationError::new(format!("{what} exceeds validation scratch memory budget"))
        })?;
        if next > self.limit {
            return Err(BytecodeValidationError::new(format!(
                "{what} requires {bytes} scratch bytes, exceeding {} byte validation budget",
                self.limit
            )));
        }
        let mut vec = Vec::new();
        vec.try_reserve_exact(count).map_err(|_| {
            BytecodeValidationError::new(format!("{what} scratch allocation failed"))
        })?;
        self.used = next;
        Ok((vec, bytes))
    }

    fn release(&mut self, bytes: usize) {
        self.used = self.used.saturating_sub(bytes);
    }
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
    validate_bytecode_summary_with_scratch_limit(bytecode, MAX_VALIDATE_SCRATCH_BYTES)
}

pub(crate) fn validate_bytecode_summary_with_scratch_limit(
    bytecode: &[u8],
    scratch_limit: usize,
) -> Result<BytecodeModuleSummary, BytecodeValidationError> {
    let mut budget = ScratchBudget::new(scratch_limit);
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
    let (mut strings, _strings_bytes) =
        budget.reserve_vec::<StringTag>(string_count, "string table")?;
    // Conservative upper bound on VM heap charges in `bytecode::load::load`:
    // main closure (48) + string table reserve (string_count * 16) + per-string
    // heap/intern overhead (40 + len) + proto table reserve.
    let mut estimated_load_heap_bytes: usize = 48usize
        .saturating_add(string_count.saturating_mul(16));
    for _ in 0..string_count {
        let length = cursor.read_count("string length", 1)?;
        let bytes = cursor.take(length, "string bytes")?;
        estimated_load_heap_bytes = estimated_load_heap_bytes
            .saturating_add(40)
            .saturating_add(length);
        strings.push(if is_scene3d_exclusive_global(bytes) {
            StringTag::Scene3dExclusive
        } else {
            StringTag::Other
        });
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
    estimated_load_heap_bytes =
        estimated_load_heap_bytes.saturating_add(proto_count.saturating_mul(16));

    let (mut proto_nups, _proto_nups_bytes) =
        budget.reserve_vec::<u8>(proto_count, "proto upvalue table")?;
    let (mut proto_pure_closure, _proto_pure_bytes) =
        budget.reserve_vec::<bool>(proto_count, "proto summary table")?;
    let (mut proto_requires_scene3d, _proto_scene3d_bytes) =
        budget.reserve_vec::<bool>(proto_count, "proto globals table")?;
    let mut references_scene3d_globals = false;
    let mut has_env_dependent_constants = false;
    for proto_index in 0..proto_count {
        let info = validate_proto(
            &mut cursor,
            version,
            types_version,
            &strings,
            &proto_nups,
            proto_count,
            proto_index,
            &mut budget,
        )?;
        proto_nups.push(info.nups);
        proto_pure_closure.push(info.returns_pure_closure);
        proto_requires_scene3d.push(info.requires_scene3d_at_load);
        references_scene3d_globals |= info.references_scene3d_globals;
        has_env_dependent_constants |= info.has_env_dependent_constants;
        estimated_load_heap_bytes =
            estimated_load_heap_bytes.saturating_add(info.estimated_load_heap_bytes);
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
        main_requires_scene3d_at_load: proto_requires_scene3d
            .get(main_id)
            .copied()
            .unwrap_or(false),
        has_env_dependent_constants,
        estimated_load_heap_bytes,
    })
}

struct ValidatedProtoInfo {
    nups: u8,
    returns_pure_closure: bool,
    references_scene3d_globals: bool,
    requires_scene3d_at_load: bool,
    has_env_dependent_constants: bool,
    estimated_load_heap_bytes: usize,
}

#[allow(clippy::too_many_arguments)]
fn validate_proto(
    cursor: &mut Cursor<'_>,
    version: u8,
    types_version: u8,
    strings: &[StringTag],
    proto_nups: &[u8],
    proto_count: usize,
    proto_index: usize,
    budget: &mut ScratchBudget,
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
    let (mut code, code_bytes) = budget.reserve_vec::<u32>(size_code, "proto instructions")?;
    for _ in 0..size_code {
        code.push(cursor.read_u32("instruction")?);
    }

    let size_k = cursor.read_count("constant count", 1)?;
    let (mut constants, constants_bytes) =
        budget.reserve_vec::<ConstantKind>(size_k, "proto constants")?;
    let mut has_env_dependent_constants = false;
    // Upper-bound proto fixed cost (128) + code/ic (16/word incl. loader reserves) +
    // constants (32/entry incl. Value reserve) + child slots (24/child).
    let mut estimated_load_heap_bytes: usize = 128usize
        .saturating_add(size_code.saturating_mul(16))
        .saturating_add(size_k.saturating_mul(32));
    for _ in 0..size_k {
        let (kind, extra_heap) = validate_constant(
            cursor,
            strings,
            proto_nups,
            proto_count,
            proto_index,
            size_k,
            &constants,
            &mut has_env_dependent_constants,
        )?;
        estimated_load_heap_bytes = estimated_load_heap_bytes.saturating_add(extra_heap);
        constants.push(kind);
    }

    let size_p = cursor.read_count("child proto count", 1)?;
    estimated_load_heap_bytes =
        estimated_load_heap_bytes.saturating_add(size_p.saturating_mul(24));
    let (mut child_nups, child_nups_bytes) =
        budget.reserve_vec::<u8>(size_p, "proto children")?;
    for _ in 0..size_p {
        let fid = cursor.read_count("child proto id", 0)?;
        validate_prior_proto(fid, proto_count, proto_index, "child proto id")?;
        child_nups.push(proto_nups.get(fid).copied().unwrap_or(u8::MAX));
    }

    let (references_scene3d_globals, stream_env_dependent) = validate_instruction_stream(
        proto_index,
        max_stack_size,
        num_params,
        nups,
        &code,
        &constants,
        &child_nups,
        budget,
    )?;
    has_env_dependent_constants |= stream_env_dependent;

    let returns_pure_closure =
        is_pure_closure_return(&code, max_stack_size, &constants, &child_nups);
    let requires_scene3d_at_load =
        references_scene3d_globals && proto_unconditionally_requires_scene3d(&code, &constants);

    drop(child_nups);
    budget.release(child_nups_bytes);
    drop(constants);
    budget.release(constants_bytes);
    drop(code);
    budget.release(code_bytes);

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
        estimated_load_heap_bytes = estimated_load_heap_bytes
            .saturating_add(size_code)
            .saturating_add(intervals.saturating_mul(8));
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
        requires_scene3d_at_load,
        has_env_dependent_constants,
        estimated_load_heap_bytes,
    })
}

fn proto_unconditionally_requires_scene3d(code: &[u32], constants: &[ConstantKind]) -> bool {
    let mut pc = 0usize;
    let mut scene3d_global_reg: Option<usize> = None;
    while let Some(&insn) = code.get(pc) {
        let o = insn_op(insn);
        let a = usize::from(insn_a(insn));
        let b = usize::from(insn_b(insn));
        let cc = usize::from(insn_c(insn));
        let next = pc.saturating_add(if op::has_aux(o) { 2 } else { 1 });
        match o {
            op::PREPVARARGS | op::NOP | op::COVERAGE => {}
            op::LOADNIL
            | op::LOADN
            | op::LOADK
            | op::LOADKX
            | op::NEWTABLE
            | op::DUPTABLE
            | op::NEWCLOSURE
            | op::DUPCLOSURE => {
                if scene3d_global_reg == Some(a) {
                    scene3d_global_reg = None;
                }
            }
            op::CAPTURE => {}
            op::LOADB => {
                if cc != 0 {
                    return false;
                }
                if scene3d_global_reg == Some(a) {
                    scene3d_global_reg = None;
                }
            }
            op::MOVE => {
                if scene3d_global_reg == Some(b) {
                    scene3d_global_reg = Some(a);
                } else if scene3d_global_reg == Some(a) {
                    scene3d_global_reg = None;
                }
            }
            op::GETGLOBAL => {
                let Some(&aux) = code.get(pc.saturating_add(1)) else {
                    return false;
                };
                if constants.get(aux as usize)
                    == Some(&ConstantKind::String(StringTag::Scene3dExclusive))
                {
                    scene3d_global_reg = Some(a);
                } else if scene3d_global_reg == Some(a) {
                    scene3d_global_reg = None;
                }
            }
            op::GETIMPORT => {
                let Some(&aux) = code.get(pc.saturating_add(1)) else {
                    return false;
                };
                let count = aux >> 30;
                let root_id = ((aux >> 20) & 1023) as usize;
                let is_scene3d_root = constants.get(root_id)
                    == Some(&ConstantKind::String(StringTag::Scene3dExclusive));
                let d_idx = usize::try_from(insn_d(insn)).ok();
                // In a safe environment `GETIMPORT` returns a non-nil cached `K[D]`
                // without consulting globals; only treat it as an unconditional
                // Scene3D global lookup when `K[D]` is guaranteed nil in `<canvas>`.
                let kv_is_nil_in_canvas = matches!(
                    d_idx.and_then(|idx| constants.get(idx)),
                    Some(ConstantKind::Nil | ConstantKind::Import { is_scene3d_root: true })
                );
                if is_scene3d_root && kv_is_nil_in_canvas {
                    if count >= 2 {
                        return true;
                    }
                    scene3d_global_reg = Some(a);
                } else if scene3d_global_reg == Some(a) {
                    scene3d_global_reg = None;
                }
            }
            op::GETTABLEKS | op::NAMECALL => {
                if scene3d_global_reg == Some(b) {
                    return true;
                }
                return false;
            }
            _ => return false,
        }
        pc = next;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn validate_constant(
    cursor: &mut Cursor<'_>,
    strings: &[StringTag],
    proto_nups: &[u8],
    proto_count: usize,
    proto_index: usize,
    size_k: usize,
    previous_constants: &[ConstantKind],
    has_import_table_keys: &mut bool,
) -> Result<(ConstantKind, usize), BytecodeValidationError> {
    let string_count = strings.len();
    let constant_tag = cursor.read_u8("constant tag")?;
    match constant_tag {
        tag::CONSTANT_NIL => Ok((ConstantKind::Nil, 0)),
        tag::CONSTANT_BOOLEAN => {
            cursor.read_u8("boolean constant")?;
            Ok((ConstantKind::Boolean, 0))
        }
        tag::CONSTANT_NUMBER => {
            let value = f64::from_le_bytes(cursor.read_array::<8>("number constant")?);
            Ok((
                ConstantKind::Number {
                    is_nan: value.is_nan(),
                },
                0,
            ))
        }
        tag::CONSTANT_VECTOR => {
            let x = f32::from_le_bytes(cursor.read_array::<4>("vector x")?);
            let y = f32::from_le_bytes(cursor.read_array::<4>("vector y")?);
            let z = f32::from_le_bytes(cursor.read_array::<4>("vector z")?);
            let _w = cursor.read_array::<4>("vector w")?;
            Ok((
                ConstantKind::Vector {
                    has_nan: x.is_nan() || y.is_nan() || z.is_nan(),
                },
                0,
            ))
        }
        tag::CONSTANT_STRING => {
            let sid = cursor.read_string_id(string_count, "string constant", true)?;
            let tag = sid
                .checked_sub(1)
                .and_then(|idx| strings.get(idx).copied())
                .unwrap_or(StringTag::Other);
            Ok((ConstantKind::String(tag), 0))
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
            let is_scene3d_root = previous_constants.get(ids[0])
                == Some(&ConstantKind::String(StringTag::Scene3dExclusive));
            Ok((ConstantKind::Import { is_scene3d_root }, 0))
        }
        tag::CONSTANT_TABLE => {
            let keys = cursor.read_count("table constant key count", 1)?;
            for _ in 0..keys {
                let key = cursor.read_count("table constant key", 0)?;
                validate_table_template_key(
                    key,
                    previous_constants,
                    "table constant key",
                    has_import_table_keys,
                )?;
            }
            let table_heap = 64usize.saturating_add(
                keys.checked_next_power_of_two()
                    .unwrap_or(usize::MAX)
                    .saturating_mul(48),
            );
            Ok((ConstantKind::Table, table_heap))
        }
        tag::CONSTANT_TABLE_WITH_CONSTANTS => {
            let keys = cursor.read_count("table-with-constants key count", 5)?;
            for _ in 0..keys {
                let key = cursor.read_count("table-with-constants key", 0)?;
                validate_table_template_key(
                    key,
                    previous_constants,
                    "table-with-constants key",
                    has_import_table_keys,
                )?;
                let constant_idx = cursor.read_i32("table-with-constants value")?;
                if let Ok(constant_idx) = usize::try_from(constant_idx) {
                    validate_constant_index(
                        constant_idx,
                        size_k.min(previous_constants.len()),
                        "table-with-constants value",
                    )?;
                }
            }
            let table_heap = 64usize.saturating_add(
                keys.checked_next_power_of_two()
                    .unwrap_or(usize::MAX)
                    .saturating_mul(48),
            );
            Ok((ConstantKind::Table, table_heap))
        }
        tag::CONSTANT_CLOSURE => {
            let fid = cursor.read_count("closure proto id", 0)?;
            validate_prior_proto(fid, proto_count, proto_index, "closure proto id")?;
            let nups = proto_nups.get(fid).copied().unwrap_or(u8::MAX);
            let closure_heap = 48usize.saturating_add(usize::from(nups).saturating_mul(16));
            Ok((ConstantKind::Closure(nups), closure_heap))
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
            Ok((ConstantKind::Integer, 0))
        }
        other => Err(BytecodeValidationError::new(format!(
            "unknown constant tag {other}"
        ))),
    }
}

fn validate_table_template_key(
    key: usize,
    previous_constants: &[ConstantKind],
    what: &str,
    has_import_table_keys: &mut bool,
) -> Result<(), BytecodeValidationError> {
    validate_constant_index(key, previous_constants.len(), what)?;
    match previous_constants.get(key) {
        Some(
            ConstantKind::Nil
            | ConstantKind::Number { is_nan: true }
            | ConstantKind::Vector { has_nan: true },
        ) => {
            return Err(BytecodeValidationError::new(format!(
                "{what} {key} is not a valid table key"
            )));
        }
        Some(ConstantKind::Import { .. }) => {
            *has_import_table_keys = true;
        }
        _ => {}
    }
    Ok(())
}

fn is_scene3d_exclusive_global(name: &[u8]) -> bool {
    matches!(name, b"Quat" | b"Mesh3D")
}

fn is_pure_closure_return(
    code: &[u32],
    max_stack_size: u8,
    constants: &[ConstantKind],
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

struct StreamChecker<'a> {
    proto_index: usize,
    max_stack_size: u8,
    nups: u8,
    code: &'a [u32],
    constants: &'a [ConstantKind],
    pc: usize,
    has_env_dependent_constants: bool,
}

impl StreamChecker<'_> {
    fn fail(&self, what: &str) -> BytecodeValidationError {
        let opcode = self.code.get(self.pc).map_or(0, |&insn| insn_op(insn));
        BytecodeValidationError::new(format!(
            "proto {} pc {} (opcode {opcode}): {what}",
            self.proto_index, self.pc
        ))
    }

    fn reg(&self, r: usize) -> Result<(), BytecodeValidationError> {
        if r < usize::from(self.max_stack_size) {
            Ok(())
        } else {
            Err(self.fail("register out of range"))
        }
    }

    fn regs(&self, first: usize, count: usize) -> Result<(), BytecodeValidationError> {
        match count.checked_sub(1) {
            None => Ok(()),
            Some(last) => self.reg(first.saturating_add(last)),
        }
    }

    fn konst(&self, index: i64) -> Result<ConstantKind, BytecodeValidationError> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.constants.get(i).copied())
            .ok_or_else(|| self.fail("constant out of range"))
    }

    fn string_k(&mut self, index: i64) -> Result<StringTag, BytecodeValidationError> {
        match self.konst(index)? {
            ConstantKind::String(tag) => Ok(tag),
            ConstantKind::Import { .. } => {
                self.has_env_dependent_constants = true;
                Ok(StringTag::Other)
            }
            _ => Err(self.fail("constant is not a string")),
        }
    }

    fn number_k(&mut self, index: i64) -> Result<(), BytecodeValidationError> {
        match self.konst(index)? {
            ConstantKind::Number { .. } => Ok(()),
            ConstantKind::Import { .. } => {
                self.has_env_dependent_constants = true;
                Ok(())
            }
            _ => Err(self.fail("constant is not a number")),
        }
    }

    fn upval(&self, index: u8) -> Result<(), BytecodeValidationError> {
        if index < self.nups {
            Ok(())
        } else {
            Err(self.fail("upvalue out of range"))
        }
    }

    fn aux(&self) -> Result<u32, BytecodeValidationError> {
        self.code
            .get(self.pc.saturating_add(1))
            .copied()
            .ok_or_else(|| self.fail("missing AUX word"))
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_instruction_stream(
    proto_index: usize,
    max_stack_size: u8,
    num_params: u8,
    nups: u8,
    code: &[u32],
    constants: &[ConstantKind],
    child_nups: &[u8],
    budget: &mut ScratchBudget,
) -> Result<(bool, bool), BytecodeValidationError> {
    // Pass 1: instruction starts, matching `verify::verify`, so every jump
    // target can be verified to land on an instruction boundary (not an AUX word).
    let (mut starts, starts_bytes) = budget.reserve_vec::<bool>(code.len(), "instruction starts")?;
    starts.resize(code.len(), false);
    let mut scan_pc = 0usize;
    while let Some(&insn) = code.get(scan_pc) {
        if let Some(start) = starts.get_mut(scan_pc) {
            *start = true;
        }
        scan_pc = scan_pc.saturating_add(if op::has_aux(insn_op(insn)) { 2 } else { 1 });
    }

    let result = (|| {
        let mut c = StreamChecker {
            proto_index,
            max_stack_size,
            nups,
            code,
            constants,
            pc: 0,
            has_env_dependent_constants: false,
        };
        let jump = |c: &StreamChecker<'_>,
                    from: usize,
                    offset: i64|
         -> Result<(), BytecodeValidationError> {
            let target = i64::try_from(from).ok().and_then(|f| f.checked_add(offset));
            match target.and_then(|t| usize::try_from(t).ok()) {
                Some(t) if starts.get(t).copied().unwrap_or(false) => Ok(()),
                _ => Err(c.fail("jump target is not an instruction")),
            }
        };

        let mut references_scene3d_globals = false;
        let mut captures_left = 0usize;
        let mut dup_captures = false;
        while let Some(&insn) = code.get(c.pc) {
            let o = insn_op(insn);
            let a = usize::from(insn_a(insn));
            let b = usize::from(insn_b(insn));
            let cc = usize::from(insn_c(insn));
            let d = i64::from(insn_d(insn));
            let next = c.pc.saturating_add(if op::has_aux(o) { 2 } else { 1 });
            if op::has_aux(o) {
                c.aux()?;
            }
            if captures_left > 0 && o != op::CAPTURE {
                return Err(c.fail("closure is missing CAPTURE instructions"));
            }
            match o {
                op::NOP | op::COVERAGE => {}
                op::LOADNIL | op::LOADN => c.reg(a)?,
                op::LOADB => {
                    c.reg(a)?;
                    jump(&c, next, cc as i64)?;
                }
                op::LOADK => {
                    c.reg(a)?;
                    c.konst(d)?;
                }
                op::LOADKX => {
                    c.reg(a)?;
                    c.konst(i64::from(c.aux()?))?;
                }
                op::MOVE | op::NOT | op::MINUS | op::LENGTH => {
                    c.reg(a)?;
                    c.reg(b)?;
                }
                op::GETGLOBAL => {
                    c.reg(a)?;
                    if c.string_k(i64::from(c.aux()?))? == StringTag::Scene3dExclusive {
                        references_scene3d_globals = true;
                    }
                }
                op::SETGLOBAL => {
                    c.reg(a)?;
                    c.string_k(i64::from(c.aux()?))?;
                }
                op::GETUPVAL | op::SETUPVAL => {
                    c.reg(a)?;
                    c.upval(insn_b(insn))?;
                }
                op::CLOSEUPVALS => {
                    if a > usize::from(max_stack_size) {
                        return Err(c.fail("register out of range"));
                    }
                }
                op::GETIMPORT => {
                    c.reg(a)?;
                    c.konst(d)?;
                    let aux = c.aux()?;
                    let count = aux >> 30;
                    if count == 0 || count > 3 {
                        return Err(c.fail("bad import path length"));
                    }
                    for (segment_idx, id) in [(aux >> 20) & 1023, (aux >> 10) & 1023, aux & 1023]
                        .into_iter()
                        .take(count as usize)
                        .enumerate()
                    {
                        let tag = c.string_k(i64::from(id))?;
                        if segment_idx == 0 && tag == StringTag::Scene3dExclusive {
                            references_scene3d_globals = true;
                        }
                    }
                }
                op::GETTABLE
                | op::SETTABLE
                | op::ADD
                | op::SUB
                | op::MUL
                | op::DIV
                | op::MOD
                | op::POW
                | op::IDIV
                | op::AND
                | op::OR => {
                    c.reg(a)?;
                    c.reg(b)?;
                    c.reg(cc)?;
                }
                op::GETTABLEKS | op::SETTABLEKS => {
                    c.reg(a)?;
                    c.reg(b)?;
                    c.string_k(i64::from(c.aux()?))?;
                }
                op::GETTABLEN | op::SETTABLEN => {
                    c.reg(a)?;
                    c.reg(b)?;
                }
                op::NEWCLOSURE => {
                    c.reg(a)?;
                    let child = usize::try_from(d)
                        .ok()
                        .and_then(|i| child_nups.get(i).copied());
                    let Some(child_upvals) = child else {
                        return Err(c.fail("child proto out of range"));
                    };
                    captures_left = usize::from(child_upvals);
                    dup_captures = false;
                }
                op::DUPCLOSURE => {
                    c.reg(a)?;
                    let ConstantKind::Closure(closure_upvals) = c.konst(d)? else {
                        return Err(c.fail("constant is not a closure"));
                    };
                    captures_left = usize::from(closure_upvals);
                    dup_captures = true;
                }
                op::CAPTURE => {
                    if captures_left == 0 {
                        return Err(c.fail("CAPTURE outside a closure"));
                    }
                    captures_left = captures_left.saturating_sub(1);
                    match insn_a(insn) {
                        CAPTURE_REF if dup_captures => {
                            return Err(c.fail("DUPCLOSURE captures by reference"));
                        }
                        CAPTURE_VAL | CAPTURE_REF => c.reg(b)?,
                        CAPTURE_UPVAL => c.upval(insn_b(insn))?,
                        _ => return Err(c.fail("unknown capture kind")),
                    }
                }
                op::NAMECALL => {
                    c.reg(a)?;
                    c.reg(a.saturating_add(1))?;
                    c.reg(b)?;
                    c.string_k(i64::from(c.aux()?))?;
                    let follows = code.get(next).map(|&i| insn_op(i));
                    if !matches!(follows, Some(op::CALL) | Some(op::CALLFB)) {
                        return Err(c.fail("NAMECALL is not followed by a call"));
                    }
                }
                op::CALL | op::CALLFB => {
                    c.reg(a)?;
                    if b > 0 {
                        c.regs(a, b)?;
                    }
                    if cc > 0 {
                        c.regs(a, cc.saturating_sub(1))?;
                    }
                }
                op::RETURN => {
                    if b > 0 {
                        c.regs(a, b.saturating_sub(1))?;
                    } else if a > usize::from(max_stack_size) {
                        return Err(c.fail("register out of range"));
                    }
                }
                op::JUMP | op::JUMPBACK => jump(&c, next, d)?,
                op::JUMPX => jump(&c, next, i64::from(insn_e(insn)))?,
                op::JUMPIF | op::JUMPIFNOT => {
                    c.reg(a)?;
                    jump(&c, next, d)?;
                }
                op::JUMPIFEQ
                | op::JUMPIFLE
                | op::JUMPIFLT
                | op::JUMPIFNOTEQ
                | op::JUMPIFNOTLE
                | op::JUMPIFNOTLT => {
                    c.reg(a)?;
                    c.reg(c.aux()? as usize)?;
                    jump(&c, c.pc.saturating_add(1), d)?;
                }
                op::JUMPXEQKNIL | op::JUMPXEQKB => {
                    c.reg(a)?;
                    jump(&c, c.pc.saturating_add(1), d)?;
                }
                op::JUMPXEQKN => {
                    c.reg(a)?;
                    c.number_k(i64::from(c.aux()? & 0x00ff_ffff))?;
                    jump(&c, c.pc.saturating_add(1), d)?;
                }
                op::JUMPXEQKS => {
                    c.reg(a)?;
                    c.string_k(i64::from(c.aux()? & 0x00ff_ffff))?;
                    jump(&c, c.pc.saturating_add(1), d)?;
                }
                op::ADDK | op::SUBK | op::MULK | op::DIVK | op::MODK | op::POWK | op::IDIVK => {
                    c.reg(a)?;
                    c.reg(b)?;
                    c.number_k(cc as i64)?;
                }
                op::ANDK | op::ORK => {
                    c.reg(a)?;
                    c.reg(b)?;
                    c.konst(cc as i64)?;
                }
                op::SUBRK | op::DIVRK => {
                    c.reg(a)?;
                    c.number_k(b as i64)?;
                    c.reg(cc)?;
                }
                op::CONCAT => {
                    c.reg(a)?;
                    if b > cc {
                        return Err(c.fail("empty CONCAT range"));
                    }
                    c.reg(cc)?;
                }
                op::NEWTABLE => c.reg(a)?,
                op::DUPTABLE => {
                    c.reg(a)?;
                    match c.konst(d)? {
                        ConstantKind::Table => {}
                        ConstantKind::Import { .. } => {
                            c.has_env_dependent_constants = true;
                        }
                        _ => return Err(c.fail("constant is not a table")),
                    }
                }
                op::SETLIST => {
                    c.reg(a)?;
                    c.reg(b)?;
                    if cc > 0 {
                        c.regs(b, cc.saturating_sub(1))?;
                    }
                }
                op::FORNPREP
                | op::FORNLOOP
                | op::FORGPREP
                | op::FORGPREP_INEXT
                | op::FORGPREP_NEXT => {
                    c.regs(a, 3)?;
                    jump(&c, next, d)?;
                }
                op::FORGLOOP => {
                    let aux = c.aux()?;
                    if aux & 0x7fff_ff00 != 0 {
                        return Err(c.fail("FORGLOOP sets reserved auxiliary bits"));
                    }
                    let vars = (aux & 0xff) as usize;
                    c.regs(a, 3usize.saturating_add(vars))?;
                    jump(&c, c.pc.saturating_add(1), d)?;
                }
                op::FASTCALL => jump(&c, next, cc as i64)?,
                op::FASTCALL1 => {
                    c.reg(b)?;
                    jump(&c, next, cc as i64)?;
                }
                op::FASTCALL2 => {
                    c.reg(b)?;
                    c.reg(c.aux()? as usize)?;
                    jump(&c, next, (cc as i64).saturating_sub(1))?;
                }
                op::FASTCALL2K => {
                    c.reg(b)?;
                    c.konst(i64::from(c.aux()?))?;
                    jump(&c, next, (cc as i64).saturating_sub(1))?;
                }
                op::FASTCALL3 => {
                    let aux = c.aux()?;
                    c.reg(b)?;
                    c.reg((aux & 0xff) as usize)?;
                    c.reg(((aux >> 8) & 0xff) as usize)?;
                    jump(&c, next, (cc as i64).saturating_sub(1))?;
                }
                op::GETVARARGS => {
                    if b > 0 {
                        c.regs(a, b.saturating_sub(1))?;
                    } else {
                        c.reg(a)?;
                    }
                }
                op::PREPVARARGS => {
                    if a != usize::from(num_params) {
                        return Err(c.fail("PREPVARARGS parameter count differs from the proto"));
                    }
                }
                op::BREAK => {
                    return Err(c.fail("BREAK needs a debugger, which this VM does not have"));
                }
                op::NATIVECALL => return Err(c.fail("NATIVECALL is native code generation only")),
                op::GETUDATAKS | op::SETUDATAKS | op::NAMECALLUDATA => {
                    return Err(
                        c.fail("userdata direct-access opcodes are never emitted by the compiler")
                    );
                }
                op::NEWCLASSMEMBER | op::NEWCLASS | op::CMPPROTO => {
                    return Err(c.fail("user-defined classes and CMPPROTO are not admitted"));
                }
                _ => return Err(c.fail("unknown opcode")),
            }
            c.pc = next;
        }
        if captures_left > 0 {
            return Err(c.fail("closure is missing CAPTURE instructions"));
        }
        Ok((references_scene3d_globals, c.has_env_dependent_constants))
    })();

    drop(starts);
    budget.release(starts_bytes);
    result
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
