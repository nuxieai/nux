//! The bytecode verifier (plan decision D7). C++ Luau trusts its compiler;
//! the device loads bytecode it did not compile, so every prototype is
//! checked before any closure over it exists:
//!
//! - every opcode is one this VM executes, and every AUX word is present;
//! - register operands (including the ranges `CALL`, `RETURN`, `SETLIST`,
//!   `CONCAT`, the loops and `GETVARARGS` touch) are below `maxstacksize`;
//! - constant operands are in range and of the kind the opcode reads;
//! - upvalue operands are below `nups`, child-proto operands below the
//!   child count;
//! - jump targets land on an instruction (not an AUX word) inside the code;
//! - `CAPTURE` appears exactly after `NEWCLOSURE`/`DUPCLOSURE`, once per
//!   upvalue of the closure, and `NAMECALL` is followed by a call.
//!
//! The interpreter does not depend on the verifier for memory safety or
//! panic-freedom (it reads code, registers and constants through checked
//! accessors whose failure is an error), only for never having to report
//! malformed code as a runtime error.

use super::{Proto, insn_a, insn_b, insn_c, insn_d, insn_e, insn_op, op};
use crate::error::{Error, LoadError};
use crate::heap::{Function, Heap};
use crate::value::Value;

const CAPTURE_VAL: u8 = 0;
const CAPTURE_REF: u8 = 1;
const CAPTURE_UPVAL: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StringTag {
    Other,
    Scene3dExclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConstantKind {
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

pub(super) enum ConstantsSource<'a> {
    Loaded { k: &'a [Value], heap: &'a Heap },
    Validated(&'a [ConstantKind]),
}

pub(super) struct VerifyError {
    pub(super) pc: usize,
    pub(super) opcode: u8,
    pub(super) what: &'static str,
}

pub(super) struct StreamSummary {
    pub(super) references_scene3d_globals: bool,
    pub(super) has_env_dependent_constants: bool,
}

struct StreamChecker<'a> {
    max_stack_size: u8,
    nups: u8,
    code: &'a [u32],
    constants: ConstantsSource<'a>,
    starts: &'a [bool],
    pc: usize,
    has_env_dependent_constants: bool,
    error: Option<&'static str>,
}

impl StreamChecker<'_> {
    #[cold]
    #[inline(never)]
    fn fail(&mut self, what: &'static str) {
        self.error = Some(what);
    }

    fn reg(&mut self, r: usize) -> Result<(), ()> {
        if r < usize::from(self.max_stack_size) {
            Ok(())
        } else {
            self.fail("register out of range");
            Err(())
        }
    }

    /// Registers `first .. first + count` (empty when `count` is 0).
    fn regs(&mut self, first: usize, count: usize) -> Result<(), ()> {
        match count.checked_sub(1) {
            None => Ok(()),
            Some(last) => self.reg(first.saturating_add(last)),
        }
    }

    fn check_konst(&mut self, index: i64) -> Result<(), ()> {
        let len = match self.constants {
            ConstantsSource::Loaded { k, .. } => k.len(),
            ConstantsSource::Validated(constants) => constants.len(),
        };
        if usize::try_from(index).ok().is_some_and(|i| i < len) {
            Ok(())
        } else {
            self.fail("constant out of range");
            Err(())
        }
    }

    fn string_k(&mut self, index: i64) -> Result<StringTag, ()> {
        let Some(i) = usize::try_from(index).ok() else {
            self.fail("constant out of range");
            return Err(());
        };
        match self.constants {
            ConstantsSource::Loaded { k, .. } => match k.get(i) {
                Some(Value::String(_)) => Ok(StringTag::Other),
                Some(_) => {
                    self.fail("constant is not a string");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
            ConstantsSource::Validated(constants) => match constants.get(i) {
                Some(ConstantKind::String(tag)) => Ok(*tag),
                Some(ConstantKind::Import { .. }) => {
                    self.has_env_dependent_constants = true;
                    Ok(StringTag::Other)
                }
                Some(_) => {
                    self.fail("constant is not a string");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
        }
    }

    fn number_k(&mut self, index: i64) -> Result<(), ()> {
        let Some(i) = usize::try_from(index).ok() else {
            self.fail("constant out of range");
            return Err(());
        };
        match self.constants {
            ConstantsSource::Loaded { k, .. } => match k.get(i) {
                Some(Value::Number(_)) => Ok(()),
                Some(_) => {
                    self.fail("constant is not a number");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
            ConstantsSource::Validated(constants) => match constants.get(i) {
                Some(ConstantKind::Number { .. }) => Ok(()),
                Some(ConstantKind::Import { .. }) => {
                    self.has_env_dependent_constants = true;
                    Ok(())
                }
                Some(_) => {
                    self.fail("constant is not a number");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
        }
    }

    fn table_k(&mut self, index: i64) -> Result<(), ()> {
        let Some(i) = usize::try_from(index).ok() else {
            self.fail("constant out of range");
            return Err(());
        };
        match self.constants {
            ConstantsSource::Loaded { k, .. } => match k.get(i) {
                Some(Value::Table(_)) => Ok(()),
                Some(_) => {
                    self.fail("constant is not a table");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
            ConstantsSource::Validated(constants) => match constants.get(i) {
                Some(ConstantKind::Table) => Ok(()),
                Some(ConstantKind::Import { .. }) => {
                    self.has_env_dependent_constants = true;
                    Ok(())
                }
                Some(_) => {
                    self.fail("constant is not a table");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
        }
    }

    fn closure_k_nups(&mut self, index: i64) -> Result<u8, ()> {
        let Some(i) = usize::try_from(index).ok() else {
            self.fail("constant out of range");
            return Err(());
        };
        match self.constants {
            ConstantsSource::Loaded { k, heap } => {
                let Some(value) = k.get(i) else {
                    self.fail("constant out of range");
                    return Err(());
                };
                let Value::Function(f) = *value else {
                    self.fail("constant is not a closure");
                    return Err(());
                };
                let Function::Lua(closure) = heap.function(f) else {
                    self.fail("constant is not a Lua closure");
                    return Err(());
                };
                Ok(heap.proto(closure.proto_id).nups)
            }
            ConstantsSource::Validated(constants) => match constants.get(i) {
                Some(ConstantKind::Closure(nups)) => Ok(*nups),
                Some(_) => {
                    self.fail("constant is not a closure");
                    Err(())
                }
                None => {
                    self.fail("constant out of range");
                    Err(())
                }
            },
        }
    }

    fn upval(&mut self, index: u8) -> Result<(), ()> {
        if index < self.nups {
            Ok(())
        } else {
            self.fail("upvalue out of range");
            Err(())
        }
    }

    fn aux(&mut self) -> Result<u32, ()> {
        match self.code.get(self.pc.saturating_add(1)).copied() {
            Some(word) => Ok(word),
            None => {
                self.fail("missing AUX word");
                Err(())
            }
        }
    }

    fn jump(&mut self, from: usize, offset: i64) -> Result<(), ()> {
        let target = i64::try_from(from).ok().and_then(|f| f.checked_add(offset));
        match target.and_then(|t| usize::try_from(t).ok()) {
            Some(t) if self.starts.get(t).copied().unwrap_or(false) => Ok(()),
            _ => {
                self.fail("jump target is not an instruction");
                Err(())
            }
        }
    }
}

/// Marks instruction-start offsets in `starts` (must have `starts.len() == code.len()`
/// and start zeroed).
pub(super) fn mark_instruction_starts(code: &[u32], starts: &mut [bool]) {
    let mut pc = 0usize;
    while let Some(&insn) = code.get(pc) {
        if let Some(start) = starts.get_mut(pc) {
            *start = true;
        }
        pc = pc.saturating_add(if op::has_aux(insn_op(insn)) { 2 } else { 1 });
    }
}

/// Shared structural instruction verifier used by both [`verify`] (loader) and
/// [`super::validate::validate_bytecode_summary`] (standalone validator).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(super) fn verify_instructions(
    max_stack_size: u8,
    num_params: u8,
    nups: u8,
    code: &[u32],
    constants: ConstantsSource<'_>,
    child_nups: &[u8],
    starts: &[bool],
) -> Result<StreamSummary, VerifyError> {
    let mut c = StreamChecker {
        max_stack_size,
        nups,
        code,
        constants,
        starts,
        pc: 0,
        has_env_dependent_constants: false,
        error: None,
    };

    let run = (|| -> Result<bool, ()> {
        let mut references_scene3d_globals = false;
        // Captures still expected after a NEWCLOSURE/DUPCLOSURE.
        let mut captures_left = 0usize;
        // DUPCLOSURE reuses a closure across calls, so it only admits captures
        // by value (C++ asserts this).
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
                c.fail("closure is missing CAPTURE instructions");
                return Err(());
            }
            match o {
                op::NOP | op::COVERAGE => {}
                op::LOADNIL | op::LOADN => c.reg(a)?,
                op::LOADB => {
                    c.reg(a)?;
                    c.jump(next, cc as i64)?;
                }
                op::LOADK => {
                    c.reg(a)?;
                    c.check_konst(d)?;
                }
                op::LOADKX => {
                    c.reg(a)?;
                    let aux = c.aux()?;
                    c.check_konst(i64::from(aux))?;
                }
                op::MOVE | op::NOT | op::MINUS | op::LENGTH => {
                    c.reg(a)?;
                    c.reg(b)?;
                }
                op::GETGLOBAL => {
                    c.reg(a)?;
                    let aux = c.aux()?;
                    if c.string_k(i64::from(aux))? == StringTag::Scene3dExclusive {
                        references_scene3d_globals = true;
                    }
                }
                op::SETGLOBAL => {
                    c.reg(a)?;
                    let aux = c.aux()?;
                    c.string_k(i64::from(aux))?;
                }
                op::GETUPVAL | op::SETUPVAL => {
                    c.reg(a)?;
                    c.upval(insn_b(insn))?;
                }
                op::CLOSEUPVALS => {
                    if a > usize::from(max_stack_size) {
                        c.fail("register out of range");
                        return Err(());
                    }
                }
                op::GETIMPORT => {
                    c.reg(a)?;
                    c.check_konst(d)?;
                    let aux = c.aux()?;
                    let count = aux >> 30;
                    if count == 0 || count > 3 {
                        c.fail("bad import path length");
                        return Err(());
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
                    let aux = c.aux()?;
                    c.string_k(i64::from(aux))?;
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
                        c.fail("child proto out of range");
                        return Err(());
                    };
                    captures_left = usize::from(child_upvals);
                    dup_captures = false;
                }
                op::DUPCLOSURE => {
                    c.reg(a)?;
                    captures_left = usize::from(c.closure_k_nups(d)?);
                    dup_captures = true;
                }
                op::CAPTURE => {
                    if captures_left == 0 {
                        c.fail("CAPTURE outside a closure");
                        return Err(());
                    }
                    captures_left = captures_left.saturating_sub(1);
                    match insn_a(insn) {
                        CAPTURE_REF if dup_captures => {
                            c.fail("DUPCLOSURE captures by reference");
                            return Err(());
                        }
                        CAPTURE_VAL | CAPTURE_REF => c.reg(b)?,
                        CAPTURE_UPVAL => c.upval(insn_b(insn))?,
                        _ => {
                            c.fail("unknown capture kind");
                            return Err(());
                        }
                    }
                }
                op::NAMECALL => {
                    c.reg(a)?;
                    c.reg(a.saturating_add(1))?;
                    c.reg(b)?;
                    let aux = c.aux()?;
                    c.string_k(i64::from(aux))?;
                    let follows = code.get(next).map(|&i| insn_op(i));
                    if !matches!(follows, Some(op::CALL) | Some(op::CALLFB)) {
                        c.fail("NAMECALL is not followed by a call");
                        return Err(());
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
                        c.fail("register out of range");
                        return Err(());
                    }
                }
                op::JUMP | op::JUMPBACK => c.jump(next, d)?,
                op::JUMPX => c.jump(next, i64::from(insn_e(insn)))?,
                op::JUMPIF | op::JUMPIFNOT => {
                    c.reg(a)?;
                    c.jump(next, d)?;
                }
                op::JUMPIFEQ
                | op::JUMPIFLE
                | op::JUMPIFLT
                | op::JUMPIFNOTEQ
                | op::JUMPIFNOTLE
                | op::JUMPIFNOTLT => {
                    c.reg(a)?;
                    let aux = c.aux()?;
                    c.reg(aux as usize)?;
                    c.jump(c.pc.saturating_add(1), d)?;
                }
                op::JUMPXEQKNIL | op::JUMPXEQKB => {
                    c.reg(a)?;
                    c.jump(c.pc.saturating_add(1), d)?;
                }
                op::JUMPXEQKN => {
                    c.reg(a)?;
                    let aux = c.aux()?;
                    c.number_k(i64::from(aux & 0x00ff_ffff))?;
                    c.jump(c.pc.saturating_add(1), d)?;
                }
                op::JUMPXEQKS => {
                    c.reg(a)?;
                    let aux = c.aux()?;
                    c.string_k(i64::from(aux & 0x00ff_ffff))?;
                    c.jump(c.pc.saturating_add(1), d)?;
                }
                op::ADDK | op::SUBK | op::MULK | op::DIVK | op::MODK | op::POWK | op::IDIVK => {
                    c.reg(a)?;
                    c.reg(b)?;
                    c.number_k(cc as i64)?;
                }
                op::ANDK | op::ORK => {
                    c.reg(a)?;
                    c.reg(b)?;
                    c.check_konst(cc as i64)?;
                }
                op::SUBRK | op::DIVRK => {
                    c.reg(a)?;
                    c.number_k(b as i64)?;
                    c.reg(cc)?;
                }
                op::CONCAT => {
                    c.reg(a)?;
                    if b > cc {
                        c.fail("empty CONCAT range");
                        return Err(());
                    }
                    c.reg(cc)?;
                }
                op::NEWTABLE => c.reg(a)?,
                op::DUPTABLE => {
                    c.reg(a)?;
                    c.table_k(d)?;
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
                    c.jump(next, d)?;
                }
                op::FORGLOOP => {
                    let aux = c.aux()?;
                    if aux & 0x7fff_ff00 != 0 {
                        c.fail("FORGLOOP sets reserved auxiliary bits");
                        return Err(());
                    }
                    let vars = (aux & 0xff) as usize;
                    c.regs(a, 3usize.saturating_add(vars))?;
                    c.jump(c.pc.saturating_add(1), d)?;
                }
                op::FASTCALL => c.jump(next, cc as i64)?,
                op::FASTCALL1 => {
                    c.reg(b)?;
                    c.jump(next, cc as i64)?;
                }
                op::FASTCALL2 => {
                    c.reg(b)?;
                    let aux = c.aux()?;
                    c.reg(aux as usize)?;
                    c.jump(next, (cc as i64).saturating_sub(1))?;
                }
                op::FASTCALL2K => {
                    c.reg(b)?;
                    let aux = c.aux()?;
                    c.check_konst(i64::from(aux))?;
                    c.jump(next, (cc as i64).saturating_sub(1))?;
                }
                op::FASTCALL3 => {
                    let aux = c.aux()?;
                    c.reg(b)?;
                    c.reg((aux & 0xff) as usize)?;
                    c.reg(((aux >> 8) & 0xff) as usize)?;
                    c.jump(next, (cc as i64).saturating_sub(1))?;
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
                        c.fail("PREPVARARGS parameter count differs from the proto");
                        return Err(());
                    }
                }
                op::BREAK => {
                    c.fail("BREAK needs a debugger, which this VM does not have");
                    return Err(());
                }
                op::NATIVECALL => {
                    c.fail("NATIVECALL is native code generation only");
                    return Err(());
                }
                op::GETUDATAKS | op::SETUDATAKS | op::NAMECALLUDATA => {
                    c.fail("userdata direct-access opcodes are never emitted by the compiler");
                    return Err(());
                }
                op::NEWCLASSMEMBER | op::NEWCLASS | op::CMPPROTO => {
                    c.fail("user-defined classes and CMPPROTO are not admitted");
                    return Err(());
                }
                _ => {
                    c.fail("unknown opcode");
                    return Err(());
                }
            }
            c.pc = next;
        }
        if captures_left > 0 {
            c.fail("closure is missing CAPTURE instructions");
            return Err(());
        }
        Ok(references_scene3d_globals)
    })();

    match run {
        Ok(references_scene3d_globals) => Ok(StreamSummary {
            references_scene3d_globals,
            has_env_dependent_constants: c.has_env_dependent_constants,
        }),
        Err(()) => {
            let opcode = code.get(c.pc).map_or(0, |&insn| insn_op(insn));
            Err(VerifyError {
                pc: c.pc,
                opcode,
                what: c.error.unwrap_or("malformed instruction"),
            })
        }
    }
}

#[cold]
#[inline(never)]
fn format_verify_error(err: VerifyError) -> Error {
    Error::Load(LoadError::Malformed(format!(
        "pc {} (opcode {}): {}",
        err.pc, err.opcode, err.what
    )))
}

/// Verifies `proto`. `child_nups` holds the upvalue count of each child.
#[inline(never)]
pub(crate) fn verify(proto: &Proto, child_nups: &[u8], heap: &Heap) -> Result<(), Error> {
    if usize::from(proto.numparams) > usize::from(proto.maxstacksize) {
        return Err(Error::Load(LoadError::Malformed(
            "more parameters than registers".to_owned(),
        )));
    }
    let mut starts = vec![false; proto.code.len()];
    mark_instruction_starts(&proto.code, &mut starts);
    verify_instructions(
        proto.maxstacksize,
        proto.numparams,
        proto.nups,
        &proto.code,
        ConstantsSource::Loaded {
            k: &proto.k,
            heap,
        },
        child_nups,
        &starts,
    )
    .map(|_| ())
    .map_err(format_verify_error)
}
