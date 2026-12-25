//! Standalone structural bytecode validator for [`crate`].
//!
//! Validates a Luau bytecode chunk without allocating a VM heap, using the
//! exact version bounds, tags, and opcodes admitted by [`super::load`] and
//! [`super::verify`]. Hosts, compilers, and publishers call
//! [`validate_bytecode`] before admitting bytecode.

use std::{error::Error, fmt};

use super::verify::{
    ConstantKind, ConstantsSource, StringTag, VerifyError, mark_instruction_starts,
    verify_instructions,
};
use super::{VERSION_MAX, VERSION_MIN, insn_a, insn_b, insn_c, insn_d, insn_op, op, tag};

/// Upper bound on temporary metadata allocations held by [`validate_bytecode_summary`]
/// (matching the default 32 MiB script VM memory cap).
const MAX_VALIDATE_SCRATCH_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytecodeValidationError {
    message: String,
}

impl BytecodeValidationError {
    #[cold]
    #[inline(never)]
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
    /// True iff the main prototype constructs a table (`NEWTABLE`/`DUPTABLE`)
    /// and does not exclusively return a closure at its `RETURN` sites (e.g.
    /// audio processor tables or utility modules).
    pub main_may_return_table: bool,
    /// True iff any table template key or typed instruction operand reads a
    /// `CONSTANT_IMPORT` whose type/non-nil validity depends on the runtime
    /// environment (e.g. `math.pi` in `ADDK`).
    pub has_env_dependent_constants: bool,
    /// Conservative upper bound in bytes on the VM heap memory required by
    /// `Vm::load` for this chunk.
    pub estimated_load_heap_bytes: usize,
}

struct ScratchBudget {
    used: usize,
    limit: usize,
}

impl ScratchBudget {
    fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    fn reserve_vec<T>(&mut self, cursor: &mut Cursor<'_>, count: usize, what: &str) -> Result<(Vec<T>, usize), ()> {
        let Some(bytes) = count.checked_mul(std::mem::size_of::<T>()) else {
            cursor.fail_fmt(format!("{what} scratch allocation size overflow"));
            return Err(());
        };
        let Some(next) = self.used.checked_add(bytes) else {
            cursor.fail_fmt(format!("{what} exceeds validation scratch memory budget"));
            return Err(());
        };
        if next > self.limit {
            cursor.fail_fmt(format!(
                "{what} requires {bytes} scratch bytes, exceeding {} byte validation budget",
                self.limit
            ));
            return Err(());
        }
        let mut vec = Vec::new();
        if vec.try_reserve_exact(count).is_err() {
            cursor.fail_fmt(format!("{what} scratch allocation failed"));
            return Err(());
        }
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
    let mut cursor = Cursor::new(bytecode);
    validate_summary_inner(&mut cursor, scratch_limit).map_err(|()| cursor.take_error())
}

fn validate_summary_inner(
    cursor: &mut Cursor<'_>,
    scratch_limit: usize,
) -> Result<BytecodeModuleSummary, ()> {
    let mut budget = ScratchBudget::new(scratch_limit);
    let version = cursor.read_u8("bytecode version")?;

    if version == 0 {
        cursor.fail_str("bytecode version 0 contains compiler diagnostics, not executable bytecode");
        return Err(());
    }

    if !(VERSION_MIN..=VERSION_MAX).contains(&version) {
        cursor.fail_fmt(format!(
            "bytecode version {version} is outside supported range {VERSION_MIN}..={VERSION_MAX}{}",
            unsupported_version_note(version)
        ));
        return Err(());
    }

    let mut types_version = 0;
    if version >= 4 {
        types_version = cursor.read_u8("bytecode type version")?;
        let min_type_version = tag::TYPE_VERSION_MIN;
        let max_type_version = tag::TYPE_VERSION_MAX;
        if !(min_type_version..=max_type_version).contains(&types_version) {
            cursor.fail_fmt(format!(
                "bytecode type version {types_version} is outside supported range {min_type_version}..={max_type_version}"
            ));
            return Err(());
        }
    }

    let string_count = cursor.read_count("string count", 1)?;
    let (mut strings, _strings_bytes) =
        budget.reserve_vec::<StringTag>(cursor, string_count, "string table")?;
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
        cursor.fail_str("proto table is empty; main proto would be out of bounds");
        return Err(());
    }
    estimated_load_heap_bytes =
        estimated_load_heap_bytes.saturating_add(proto_count.saturating_mul(16));

    let (mut proto_nups, _proto_nups_bytes) =
        budget.reserve_vec::<u8>(cursor, proto_count, "proto upvalue table")?;
    let (mut proto_pure_closure, _proto_pure_bytes) =
        budget.reserve_vec::<bool>(cursor, proto_count, "proto summary table")?;
    let (mut proto_requires_scene3d, _proto_scene3d_bytes) =
        budget.reserve_vec::<bool>(cursor, proto_count, "proto globals table")?;
    let (mut proto_may_return_table, _proto_table_bytes) =
        budget.reserve_vec::<bool>(cursor, proto_count, "proto table return table")?;
    let mut references_scene3d_globals = false;
    let mut has_env_dependent_constants = false;
    for proto_index in 0..proto_count {
        let info = validate_proto(
            cursor,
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
        proto_may_return_table.push(info.may_return_table);
        references_scene3d_globals |= info.references_scene3d_globals;
        has_env_dependent_constants |= info.has_env_dependent_constants;
        estimated_load_heap_bytes =
            estimated_load_heap_bytes.saturating_add(info.estimated_load_heap_bytes);
    }

    let main_id = cursor.read_count("main proto id", 0)?;
    let Some(&main_nups) = proto_nups.get(main_id) else {
        cursor.fail_fmt(format!(
            "main proto id {main_id} out of bounds for {proto_count} protos"
        ));
        return Err(());
    };
    if main_nups != 0 {
        cursor.fail_fmt(format!("main proto {main_id} has {main_nups} upvalues"));
        return Err(());
    }
    if cursor.remaining() != 0 {
        cursor.fail_fmt(format!(
            "trailing {} bytes after main proto id",
            cursor.remaining()
        ));
        return Err(());
    }

    Ok(BytecodeModuleSummary {
        main_returns_pure_closure: proto_pure_closure.get(main_id).copied().unwrap_or(false),
        references_scene3d_globals,
        main_requires_scene3d_at_load: proto_requires_scene3d
            .get(main_id)
            .copied()
            .unwrap_or(false),
        main_may_return_table: proto_may_return_table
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
    may_return_table: bool,
    has_env_dependent_constants: bool,
    estimated_load_heap_bytes: usize,
}

#[inline(never)]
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
) -> Result<ValidatedProtoInfo, ()> {
    let string_count = strings.len();
    let max_stack_size = cursor.read_u8("proto maxstacksize")?;
    let num_params = cursor.read_u8("proto numparams")?;
    let nups = cursor.read_u8("proto nups")?;
    cursor.read_u8("proto is_vararg")?;

    if num_params > max_stack_size {
        cursor.fail_fmt(format!(
            "proto {proto_index} numparams {num_params} exceeds maxstacksize {max_stack_size}"
        ));
        return Err(());
    }

    if version >= 4 {
        cursor.read_u8("proto flags")?;
        match types_version {
            1 => {
                let type_size = cursor.read_count("typeinfo size", 1)?;
                if type_size != 0 {
                    if type_size < 2 {
                        cursor.fail_str("v1 typeinfo is too short for function header");
                        return Err(());
                    }
                    let typeinfo = cursor.peek(type_size, "typeinfo bytes")?;
                    let expected = usize::from(num_params).saturating_add(2);
                    if type_size != expected {
                        cursor.fail_fmt(format!(
                            "v1 typeinfo size {type_size} does not match numparams {num_params}"
                        ));
                        return Err(());
                    }
                    let header_matches = matches!(
                        typeinfo,
                        [kind, params, ..] if *kind == tag::TYPE_FUNCTION && *params == num_params
                    );
                    if !header_matches {
                        cursor.fail_str("v1 typeinfo function header mismatch");
                        return Err(());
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
    let (mut code, code_bytes) =
        budget.reserve_vec::<u32>(cursor, size_code, "proto instructions")?;
    for _ in 0..size_code {
        code.push(cursor.read_u32("instruction")?);
    }

    let size_k = cursor.read_count("constant count", 1)?;
    let (mut constants, constants_bytes) =
        budget.reserve_vec::<ConstantKind>(cursor, size_k, "proto constants")?;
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
        budget.reserve_vec::<u8>(cursor, size_p, "proto children")?;
    for _ in 0..size_p {
        let fid = cursor.read_count("child proto id", 0)?;
        validate_prior_proto(cursor, fid, proto_count, proto_index, "child proto id")?;
        child_nups.push(proto_nups.get(fid).copied().unwrap_or(u8::MAX));
    }

    let (references_scene3d_globals, stream_env_dependent) = validate_instruction_stream(
        cursor,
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
    let may_return_table = proto_may_return_table(&code, num_params);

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
            cursor.fail_fmt(format!("linegaplog2 {line_gap_log2} is too large"));
            return Err(());
        }
        let intervals = match size_code.checked_sub(1) {
            None => 0,
            Some(last_pc) => {
                let Some(shifted) = last_pc.checked_shr(u32::from(line_gap_log2)) else {
                    cursor.fail_fmt(format!("linegaplog2 {line_gap_log2} is too large"));
                    return Err(());
                };
                let Some(n) = shifted.checked_add(1) else {
                    cursor.fail_str("abslineinfo size overflow");
                    return Err(());
                };
                n
            }
        };
        estimated_load_heap_bytes = estimated_load_heap_bytes
            .saturating_add(size_code)
            .saturating_add(intervals.saturating_mul(8));
        cursor.skip(size_code, "lineinfo byte deltas")?;
        let Some(abs_bytes) = intervals.checked_mul(4) else {
            cursor.fail_str("abslineinfo size overflow");
            return Err(());
        };
        cursor.skip(abs_bytes, "absolute lineinfo")?;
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
            cursor.fail_fmt(format!(
                "upvalue name count {size_upvalues} does not match nups {nups}"
            ));
            return Err(());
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
                cursor.fail_fmt(format!("unsupported feedback slot type {slot_type}"));
                return Err(());
            }
            cursor.read_var_u32("feedback call target pc")?;
        }
    }

    Ok(ValidatedProtoInfo {
        nups,
        returns_pure_closure,
        references_scene3d_globals,
        requires_scene3d_at_load,
        may_return_table,
        has_env_dependent_constants,
        estimated_load_heap_bytes,
    })
}

fn proto_may_return_table(code: &[u32], num_params: u8) -> bool {
    #[inline]
    fn set_bit(bits: &mut [u64; 4], reg: u8) {
        let word = usize::from(reg >> 6);
        let bit = u32::from(reg & 63);
        if let Some(slot) = bits.get_mut(word) {
            *slot |= 1u64 << bit;
        }
    }
    #[inline]
    fn has_bit(bits: &[u64; 4], reg: u8) -> bool {
        let word = usize::from(reg >> 6);
        let bit = u32::from(reg & 63);
        bits.get(word).is_some_and(|w| (*w & (1u64 << bit)) != 0)
    }

    // Track registers that are ONLY ever written by NEWCLOSURE/DUPCLOSURE
    // (never by params, CALL results, or other ops). Any `RETURN R, 2` of such
    // a register unconditionally returns a closure regardless of control flow.
    let mut closure_written = [0u64; 4];
    let mut non_closure_written = [0u64; 4];
    for p in 0..num_params {
        set_bit(&mut non_closure_written, p);
    }
    let mut saw_table_or_call = false;
    let mut saw_return = false;
    let mut pc = 0usize;
    while let Some(&insn) = code.get(pc) {
        let o = insn_op(insn);
        let a = insn_a(insn);
        let next = pc.saturating_add(if op::has_aux(o) { 2 } else { 1 });
        match o {
            op::NEWCLOSURE | op::DUPCLOSURE => {
                set_bit(&mut closure_written, a);
            }
            op::NEWTABLE | op::DUPTABLE => {
                saw_table_or_call = true;
                set_bit(&mut non_closure_written, a);
            }
            op::CALL => {
                saw_table_or_call = true;
                let c = insn_c(insn);
                let end = if c == 0 {
                    u8::MAX
                } else {
                    a.saturating_add(c.saturating_sub(2))
                };
                for reg in a..=end {
                    set_bit(&mut non_closure_written, reg);
                }
            }
            op::RETURN => {
                saw_return = true;
            }
            op::CAPTURE
            | op::NOP
            | op::BREAK
            | op::PREPVARARGS
            | op::COVERAGE
            | op::CLOSEUPVALS
            | op::SETUPVAL
            | op::SETGLOBAL
            | op::SETTABLE
            | op::SETTABLEKS
            | op::SETTABLEN
            | op::SETLIST
            | op::JUMP
            | op::JUMPBACK
            | op::JUMPIF
            | op::JUMPIFNOT
            | op::JUMPIFEQ
            | op::JUMPIFLE
            | op::JUMPIFLT
            | op::JUMPIFNOTEQ
            | op::JUMPIFNOTLE
            | op::JUMPIFNOTLT
            | op::JUMPX
            | op::JUMPXEQKNIL
            | op::JUMPXEQKB
            | op::JUMPXEQKN
            | op::JUMPXEQKS => {}
            op::NAMECALL | op::NAMECALLUDATA => {
                set_bit(&mut non_closure_written, a);
                set_bit(&mut non_closure_written, a.saturating_add(1));
            }
            op::FORNPREP
            | op::FORNLOOP
            | op::FORGPREP
            | op::FORGPREP_INEXT
            | op::FORGPREP_NEXT => {
                for reg in a..=a.saturating_add(2) {
                    set_bit(&mut non_closure_written, reg);
                }
            }
            op::FORGLOOP => {
                let nvars = code
                    .get(pc.saturating_add(1))
                    .map_or(u8::MAX, |aux| (*aux & 0xff) as u8);
                let end = a.saturating_add(2).saturating_add(nvars);
                for reg in a..=end {
                    set_bit(&mut non_closure_written, reg);
                }
            }
            op::GETVARARGS => {
                let b = insn_b(insn);
                let end = if b == 0 {
                    u8::MAX
                } else {
                    a.saturating_add(b.saturating_sub(2))
                };
                for reg in a..=end {
                    set_bit(&mut non_closure_written, reg);
                }
            }
            _ => {
                set_bit(&mut non_closure_written, a);
            }
        }
        pc = next;
    }
    if !saw_table_or_call || !saw_return {
        return false;
    }
    // Check whether EVERY `RETURN` returns a single definitely-closure register.
    let mut pc = 0usize;
    while let Some(&insn) = code.get(pc) {
        let o = insn_op(insn);
        let next = pc.saturating_add(if op::has_aux(o) { 2 } else { 1 });
        if o == op::RETURN {
            let a = insn_a(insn);
            let b = insn_b(insn);
            let is_pure_closure_ret =
                b == 2 && has_bit(&closure_written, a) && !has_bit(&non_closure_written, a);
            if !is_pure_closure_ret {
                return true;
            }
        }
        pc = next;
    }
    false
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
) -> Result<(ConstantKind, usize), ()> {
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
                cursor.fail_str("import constant has zero path segments");
                return Err(());
            }
            let ids = [
                ((id >> 20) & 1023) as usize,
                ((id >> 10) & 1023) as usize,
                (id & 1023) as usize,
            ];
            for &key in ids.iter().take(count) {
                if key >= previous_constants.len() {
                    cursor.fail_fmt(format!(
                        "import constant key {key} is not a prior constant"
                    ));
                    return Err(());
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
                    cursor,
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
                    cursor,
                    key,
                    previous_constants,
                    "table-with-constants key",
                    has_import_table_keys,
                )?;
                let constant_idx = cursor.read_i32("table-with-constants value")?;
                if let Ok(constant_idx) = usize::try_from(constant_idx) {
                    validate_constant_index(
                        cursor,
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
            validate_prior_proto(cursor, fid, proto_count, proto_index, "closure proto id")?;
            let nups = proto_nups.get(fid).copied().unwrap_or(u8::MAX);
            let closure_heap = 48usize.saturating_add(usize::from(nups).saturating_mul(16));
            Ok((ConstantKind::Closure(nups), closure_heap))
        }
        tag::CONSTANT_CLASS_SHAPE => {
            cursor.fail_str("class shape constants (user-defined classes) are not supported");
            Err(())
        }
        tag::CONSTANT_VECTORD => {
            cursor.fail_str("double-precision vector constants (bytecode v13) are not supported");
            Err(())
        }
        tag::CONSTANT_INTEGER => {
            cursor.read_u8("integer constant sign")?;
            cursor.read_var_u64("integer constant magnitude")?;
            Ok((ConstantKind::Integer, 0))
        }
        other => {
            cursor.fail_fmt(format!("unknown constant tag {other}"));
            Err(())
        }
    }
}

fn validate_table_template_key(
    cursor: &mut Cursor<'_>,
    key: usize,
    previous_constants: &[ConstantKind],
    what: &str,
    has_import_table_keys: &mut bool,
) -> Result<(), ()> {
    validate_constant_index(cursor, key, previous_constants.len(), what)?;
    match previous_constants.get(key) {
        Some(
            ConstantKind::Nil
            | ConstantKind::Number { is_nan: true }
            | ConstantKind::Vector { has_nan: true },
        ) => {
            cursor.fail_fmt(format!("{what} {key} is not a valid table key"));
            return Err(());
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

#[cold]
#[inline(never)]
fn fail_stream_error(cursor: &mut Cursor<'_>, proto_index: usize, err: VerifyError) {
    cursor.fail_fmt(format!(
        "proto {proto_index} pc {} (opcode {}): {}",
        err.pc, err.opcode, err.what
    ));
}

#[allow(clippy::too_many_arguments)]
fn validate_instruction_stream(
    cursor: &mut Cursor<'_>,
    proto_index: usize,
    max_stack_size: u8,
    num_params: u8,
    nups: u8,
    code: &[u32],
    constants: &[ConstantKind],
    child_nups: &[u8],
    budget: &mut ScratchBudget,
) -> Result<(bool, bool), ()> {
    // Pass 1: instruction starts, matching `verify::verify`, so every jump
    // target can be verified to land on an instruction boundary (not an AUX word).
    let (mut starts, starts_bytes) =
        budget.reserve_vec::<bool>(cursor, code.len(), "instruction starts")?;
    starts.resize(code.len(), false);
    mark_instruction_starts(code, &mut starts);

    let result = verify_instructions(
        max_stack_size,
        num_params,
        nups,
        code,
        ConstantsSource::Validated(constants),
        child_nups,
        &starts,
    );

    drop(starts);
    budget.release(starts_bytes);

    match result {
        Ok(summary) => Ok((
            summary.references_scene3d_globals,
            summary.has_env_dependent_constants,
        )),
        Err(err) => {
            fail_stream_error(cursor, proto_index, err);
            Err(())
        }
    }
}

fn validate_constant_index(
    cursor: &mut Cursor<'_>,
    index: usize,
    len: usize,
    what: &str,
) -> Result<(), ()> {
    if index >= len {
        cursor.fail_fmt(format!("{what} {index} out of bounds for {len} constants"));
        return Err(());
    }
    Ok(())
}

fn validate_prior_proto(
    cursor: &mut Cursor<'_>,
    fid: usize,
    proto_count: usize,
    current_index: usize,
    what: &str,
) -> Result<(), ()> {
    if fid >= proto_count {
        cursor.fail_fmt(format!("{what} {fid} out of bounds for {proto_count} protos"));
        return Err(());
    }
    if fid >= current_index {
        cursor.fail_fmt(format!(
            "{what} {fid} is not loaded before proto {current_index}"
        ));
        return Err(());
    }
    Ok(())
}

struct Cursor<'a> {
    data: &'a [u8],
    rest: &'a [u8],
    error: Option<BytecodeValidationError>,
}

const VAR_U32_SHIFTS: [u32; 5] = [0, 7, 14, 21, 28];
const VAR_U64_SHIFTS: [u32; 10] = [0, 7, 14, 21, 28, 35, 42, 49, 56, 63];

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            rest: data,
            error: None,
        }
    }

    #[cold]
    #[inline(never)]
    fn fail_str(&mut self, message: &str) {
        self.error = Some(BytecodeValidationError::new(message));
    }

    #[cold]
    #[inline(never)]
    fn fail_fmt(&mut self, message: String) {
        self.error = Some(BytecodeValidationError::new(message));
    }

    #[cold]
    #[inline(never)]
    fn fail_eof(&mut self, len: usize, what: &str) {
        self.error = Some(BytecodeValidationError::new(format!(
            "unexpected EOF reading {what}: need {len} bytes at offset {}, only {} remain",
            self.offset(),
            self.remaining()
        )));
    }

    #[cold]
    #[inline(never)]
    fn take_error(&mut self) -> BytecodeValidationError {
        self.error
            .take()
            .unwrap_or_else(|| BytecodeValidationError::new("bytecode validation failed"))
    }

    fn offset(&self) -> usize {
        self.data.len().saturating_sub(self.rest.len())
    }

    fn remaining(&self) -> usize {
        self.rest.len()
    }

    fn read_array<const N: usize>(&mut self, what: &str) -> Result<[u8; N], ()> {
        let Some((bytes, rest)) = self.rest.split_first_chunk::<N>() else {
            self.fail_eof(N, what);
            return Err(());
        };
        self.rest = rest;
        Ok(*bytes)
    }

    fn read_u8(&mut self, what: &str) -> Result<u8, ()> {
        let [byte] = self.read_array(what)?;
        Ok(byte)
    }

    fn read_u32(&mut self, what: &str) -> Result<u32, ()> {
        Ok(u32::from_le_bytes(self.read_array(what)?))
    }

    fn read_i32(&mut self, what: &str) -> Result<i32, ()> {
        Ok(i32::from_le_bytes(self.read_array(what)?))
    }

    fn read_var_u32(&mut self, what: &str) -> Result<u32, ()> {
        let mut result = 0u32;
        for (byte_index, shift) in VAR_U32_SHIFTS.into_iter().enumerate() {
            let byte = self.read_u8(what)?;
            let payload = u32::from(byte & 0x7f);
            if byte_index == 4 && payload > 0x0f {
                self.fail_fmt(format!(
                    "{what} varint overflows u32 at offset {}",
                    self.offset()
                ));
                return Err(());
            }
            result |= payload.checked_shl(shift).unwrap_or(0);
            if byte & 0x80 == 0 {
                return Ok(result);
            }
        }
        self.fail_fmt(format!(
            "{what} varint exceeds 5 bytes at offset {}",
            self.offset()
        ));
        Err(())
    }

    fn read_var_u64(&mut self, what: &str) -> Result<u64, ()> {
        let mut result = 0u64;
        for (byte_index, shift) in VAR_U64_SHIFTS.into_iter().enumerate() {
            let byte = self.read_u8(what)?;
            let payload = u64::from(byte & 0x7f);
            if byte_index == 9 && payload > 0x01 {
                self.fail_fmt(format!(
                    "{what} varint overflows u64 at offset {}",
                    self.offset()
                ));
                return Err(());
            }
            result |= payload.checked_shl(shift).unwrap_or(0);
            if byte & 0x80 == 0 {
                return Ok(result);
            }
        }
        self.fail_fmt(format!(
            "{what} varint exceeds 10 bytes at offset {}",
            self.offset()
        ));
        Err(())
    }

    fn read_count(&mut self, what: &str, min_width: usize) -> Result<usize, ()> {
        let count = self.read_var_u32(what)?;
        let Ok(count) = usize::try_from(count) else {
            self.fail_fmt(format!("{what} does not fit in usize"));
            return Err(());
        };
        self.ensure_min_remaining(count, min_width, what)?;
        Ok(count)
    }

    fn read_string_id(
        &mut self,
        string_count: usize,
        what: &str,
        nonzero: bool,
    ) -> Result<usize, ()> {
        let string_id = self.read_count(what, 0)?;
        if string_id == 0 {
            if nonzero {
                self.fail_fmt(format!("{what} cannot be string id 0"));
                return Err(());
            }
            return Ok(0);
        }
        if string_id > string_count {
            self.fail_fmt(format!(
                "{what} string id {string_id} out of bounds for {string_count} strings"
            ));
            return Err(());
        }
        Ok(string_id)
    }

    fn ensure_min_remaining(
        &mut self,
        count: usize,
        min_width: usize,
        what: &str,
    ) -> Result<(), ()> {
        let Some(min_bytes) = count.checked_mul(min_width) else {
            self.fail_fmt(format!("{what} minimum byte count overflow"));
            return Err(());
        };
        if min_bytes > self.remaining() {
            self.fail_fmt(format!(
                "{what} count {count} requires at least {min_bytes} bytes, only {} remain",
                self.remaining()
            ));
            return Err(());
        }
        Ok(())
    }

    fn peek(&mut self, len: usize, what: &str) -> Result<&'a [u8], ()> {
        match self.rest.get(..len) {
            Some(bytes) => Ok(bytes),
            None => {
                self.fail_eof(len, what);
                Err(())
            }
        }
    }

    fn take(&mut self, len: usize, what: &str) -> Result<&'a [u8], ()> {
        let Some((bytes, rest)) = self.rest.split_at_checked(len) else {
            self.fail_eof(len, what);
            return Err(());
        };
        self.rest = rest;
        Ok(bytes)
    }

    fn skip(&mut self, len: usize, what: &str) -> Result<(), ()> {
        let _ = self.take(len, what)?;
        Ok(())
    }
}
