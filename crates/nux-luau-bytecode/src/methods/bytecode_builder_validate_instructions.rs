use crate::macros::vconst::VCONST;
use crate::macros::vconstany::VCONSTANY;
use crate::macros::vjump::VJUMP;
use crate::macros::vreg::VREG;
use crate::macros::vregrange::VREGRANGE;
use crate::macros::vupval::VUPVAL;
use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_capture_type::LuauCaptureType;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::get_op_length::get_op_length;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_a::LUAU_INSN_A;
use nux_luau_common::macros::luau_insn_aux_kv_16::LUAU_INSN_AUX_KV16;
use nux_luau_common::macros::luau_insn_b::LUAU_INSN_B;
use nux_luau_common::macros::luau_insn_c::LUAU_INSN_C;
use nux_luau_common::macros::luau_insn_d::LUAU_INSN_D;
use nux_luau_common::macros::luau_insn_e::LUAU_INSN_E;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

impl BytecodeBuilder<'_> {
    pub fn validate_instructions(&self) {
        let current_function = self.current_function;
        LUAU_ASSERT!(current_function != !0u32);

        let Some(func) = self.functions.get(current_function as usize) else {
            LUAU_ASSERT!(false);
            return;
        };

        // tag instruction offsets so that we can validate jumps
        let mut insnvalid = vec![0u8; self.insns.len()];

        let mut i: usize = 0;
        while let Some(&insn) = self.insns.get(i) {
            let op = LuauOpcode::from(LUAU_INSN_OP(insn) as u8);

            if let Some(slot) = insnvalid.get_mut(i) {
                *slot = 1;
            }

            let op_len = get_op_length(op) as usize;
            i = i.saturating_add(op_len);
            LUAU_ASSERT!(i <= self.insns.len());
        }

        let mut open_captures: Vec<u8> = Vec::new();
        let insn_at = |idx: usize| self.insns.get(idx).copied().unwrap_or(0);

        // validate individual instructions
        i = 0;
        while let Some(&insn) = self.insns.get(i) {
            let op = LuauOpcode::from(LUAU_INSN_OP(insn) as u8);
            let next1 = insn_at(i.saturating_add(1));
            let next2 = insn_at(i.saturating_add(2));

            match op {
                LuauOpcode::LOP_LOADNIL => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                }
                LuauOpcode::LOP_LOADB => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    let b_val = LUAU_INSN_B(insn) as u8;
                    LUAU_ASSERT!(b_val == 0 || b_val == 1);
                    VJUMP!(LUAU_INSN_C(insn) as i32, i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_LOADN => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                }
                LuauOpcode::LOP_LOADK => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONSTANY!(LUAU_INSN_D(insn) as usize, self);
                }
                LuauOpcode::LOP_MOVE => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                }
                LuauOpcode::LOP_GETGLOBAL | LuauOpcode::LOP_SETGLOBAL => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!(next1 as usize, String, self);
                }
                LuauOpcode::LOP_GETUPVAL | LuauOpcode::LOP_SETUPVAL => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VUPVAL!(LUAU_INSN_B(insn) as u8, func);
                }
                LuauOpcode::LOP_CLOSEUPVALS => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    while open_captures.last().is_some_and(|&r| r >= reg_a) {
                        open_captures.pop();
                    }
                }
                LuauOpcode::LOP_GETIMPORT => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!(LUAU_INSN_D(insn) as usize, Import, self);
                    let id = next1;
                    LUAU_ASSERT!((id >> 30) != 0); // import chain with length 1-3
                    let mut j: u32 = 0;
                    while j < (id >> 30) {
                        let shift = 20u32.saturating_sub(10u32.saturating_mul(j));
                        VCONST!(((id >> shift) & 1023) as usize, String, self);
                        j = j.saturating_add(1);
                    }
                }
                LuauOpcode::LOP_GETTABLE | LuauOpcode::LOP_SETTABLE => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VREG!(LUAU_INSN_C(insn) as u8, func);
                }
                LuauOpcode::LOP_GETTABLEKS | LuauOpcode::LOP_SETTABLEKS => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VCONST!(next1 as usize, String, self);
                }
                LuauOpcode::LOP_GETTABLEN | LuauOpcode::LOP_SETTABLEN => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                }
                LuauOpcode::LOP_NEWCLOSURE => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    let numupvalues = if nux_luau_common::FFlag::LuauVirtualBcBuilder.get() {
                        self.validate_proto(LUAU_INSN_D(insn)) as u32
                    } else {
                        let proto_idx = LUAU_INSN_D(insn) as usize;
                        LUAU_ASSERT!(proto_idx < self.protos.len());
                        let proto_val = self.protos.get(proto_idx).copied().unwrap_or(u32::MAX);
                        LUAU_ASSERT!(proto_val < self.functions.len() as u32);
                        self.functions
                            .get(proto_val as usize)
                            .map(|f| f.numupvalues as u32)
                            .unwrap_or(0)
                    };

                    for j in 0..numupvalues {
                        let cidx = i.saturating_add(1).saturating_add(j as usize);
                        LUAU_ASSERT!(cidx < self.insns.len());
                        let cinsn = insn_at(cidx);
                        LUAU_ASSERT!(LUAU_INSN_OP(cinsn) == LuauOpcode::LOP_CAPTURE as u32);
                    }
                }
                LuauOpcode::LOP_NAMECALL => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VCONST!(next1 as usize, String, self);
                    LUAU_ASSERT!(
                        LUAU_INSN_OP(next2) == LuauOpcode::LOP_CALLFB as u32
                            || LUAU_INSN_OP(next2) == LuauOpcode::LOP_CALL as u32
                    );
                }
                LuauOpcode::LOP_CALL | LuauOpcode::LOP_CALLFB => {
                    let nparams = (LUAU_INSN_B(insn) as i32).wrapping_sub(1);
                    let nresults = (LUAU_INSN_C(insn) as i32).wrapping_sub(1);
                    let reg_a = LUAU_INSN_A(insn) as u8;
                    VREG!(reg_a, func);
                    VREGRANGE!((reg_a as u32).saturating_add(1), nparams, func);
                    VREGRANGE!(reg_a, nresults, func);
                }
                LuauOpcode::LOP_RETURN => {
                    let nresults = (LUAU_INSN_B(insn) as i32).wrapping_sub(1);
                    VREGRANGE!(LUAU_INSN_A(insn) as u8, nresults, func);
                }
                LuauOpcode::LOP_JUMP => {
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_JUMPIF | LuauOpcode::LOP_JUMPIFNOT => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_JUMPIFEQ
                | LuauOpcode::LOP_JUMPIFLE
                | LuauOpcode::LOP_JUMPIFLT
                | LuauOpcode::LOP_JUMPIFNOTEQ
                | LuauOpcode::LOP_JUMPIFNOTLE
                | LuauOpcode::LOP_JUMPIFNOTLT => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(next1 as u8, func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_JUMPXEQKNIL | LuauOpcode::LOP_JUMPXEQKB => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_JUMPXEQKN => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!((next1 & 0xffffff) as usize, Number, self);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_JUMPXEQKS => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!((next1 & 0xffffff) as usize, String, self);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_ADD
                | LuauOpcode::LOP_SUB
                | LuauOpcode::LOP_MUL
                | LuauOpcode::LOP_DIV
                | LuauOpcode::LOP_MOD
                | LuauOpcode::LOP_POW => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VREG!(LUAU_INSN_C(insn) as u8, func);
                }
                LuauOpcode::LOP_ADDK
                | LuauOpcode::LOP_SUBK
                | LuauOpcode::LOP_MULK
                | LuauOpcode::LOP_DIVK
                | LuauOpcode::LOP_MODK
                | LuauOpcode::LOP_POWK => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VCONST!(LUAU_INSN_C(insn) as usize, Number, self);
                }
                LuauOpcode::LOP_SUBRK | LuauOpcode::LOP_DIVRK => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!(LUAU_INSN_B(insn) as usize, Number, self);
                    VREG!(LUAU_INSN_C(insn) as u8, func);
                }
                LuauOpcode::LOP_AND | LuauOpcode::LOP_OR => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VREG!(LUAU_INSN_C(insn) as u8, func);
                }
                LuauOpcode::LOP_ANDK | LuauOpcode::LOP_ORK => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VCONSTANY!(LUAU_INSN_C(insn) as usize, self);
                }
                LuauOpcode::LOP_CONCAT => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VREG!(LUAU_INSN_C(insn) as u8, func);
                    LUAU_ASSERT!(LUAU_INSN_B(insn) <= LUAU_INSN_C(insn));
                }
                LuauOpcode::LOP_NOT | LuauOpcode::LOP_MINUS | LuauOpcode::LOP_LENGTH => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                }
                LuauOpcode::LOP_NEWTABLE => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                }
                LuauOpcode::LOP_DUPTABLE => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!(LUAU_INSN_D(insn) as usize, Table, self);
                }
                LuauOpcode::LOP_SETLIST => {
                    let count = (LUAU_INSN_C(insn) as i32).wrapping_sub(1);
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREGRANGE!(LUAU_INSN_B(insn) as u8, count, func);
                }
                LuauOpcode::LOP_FORNPREP | LuauOpcode::LOP_FORNLOOP => {
                    VREG!(LUAU_INSN_A(insn).saturating_add(2), func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_FORGPREP => {
                    VREG!(LUAU_INSN_A(insn).saturating_add(3), func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_FORGLOOP => {
                    VREG!(
                        LUAU_INSN_A(insn)
                            .saturating_add(2)
                            .saturating_add(next1 & 0xff),
                        func
                    );
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                    LUAU_ASSERT!((next1 as u8) >= 1);
                }
                LuauOpcode::LOP_FORGPREP_INEXT | LuauOpcode::LOP_FORGPREP_NEXT => {
                    VREG!(LUAU_INSN_A(insn).saturating_add(4), func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_GETVARARGS => {
                    let nresults = (LUAU_INSN_B(insn) as i32).wrapping_sub(1);
                    VREGRANGE!(LUAU_INSN_A(insn) as u8, nresults, func);
                }
                LuauOpcode::LOP_DUPCLOSURE => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONST!(LUAU_INSN_D(insn) as usize, Closure, self);
                    let numupvalues = if nux_luau_common::FFlag::LuauVirtualBcBuilder.get() {
                        self.validate_closure(LUAU_INSN_D(insn)) as u32
                    } else {
                        let proto = self
                            .constants
                            .get(LUAU_INSN_D(insn) as usize)
                            .map(|c| c.value.as_closure())
                            .unwrap_or(u32::MAX);
                        LUAU_ASSERT!(proto < self.functions.len() as u32);
                        self.functions
                            .get(proto as usize)
                            .map(|f| f.numupvalues as u32)
                            .unwrap_or(0)
                    };

                    for j in 0..numupvalues {
                        let cidx = i.saturating_add(1).saturating_add(j as usize);
                        LUAU_ASSERT!(cidx < self.insns.len());
                        let cinsn = insn_at(cidx);
                        LUAU_ASSERT!(LUAU_INSN_OP(cinsn) == LuauOpcode::LOP_CAPTURE as u32);
                        let capture_type = LUAU_INSN_A(cinsn) as u8;
                        LUAU_ASSERT!(
                            capture_type == LuauCaptureType::LCT_VAL as u8
                                || capture_type == LuauCaptureType::LCT_UPVAL as u8
                        );
                    }
                }
                LuauOpcode::LOP_PREPVARARGS => {
                    LUAU_ASSERT!(LUAU_INSN_A(insn) == func.numparams as u32);
                    LUAU_ASSERT!(func.isvararg);
                }
                LuauOpcode::LOP_BREAK => {}
                LuauOpcode::LOP_JUMPBACK => {
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_LOADKX => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VCONSTANY!(next1 as usize, self);
                }
                LuauOpcode::LOP_JUMPX => {
                    VJUMP!(LUAU_INSN_E(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_FASTCALL => {
                    VJUMP!(LUAU_INSN_C(insn), i, self.insns, insnvalid);
                    let target_idx = i
                        .saturating_add(1)
                        .saturating_add(LUAU_INSN_C(insn) as usize);
                    LUAU_ASSERT!(LUAU_INSN_OP(insn_at(target_idx)) == LuauOpcode::LOP_CALL as u32);
                }
                LuauOpcode::LOP_FASTCALL1 => {
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VJUMP!(LUAU_INSN_C(insn), i, self.insns, insnvalid);
                    let target_idx = i
                        .saturating_add(1)
                        .saturating_add(LUAU_INSN_C(insn) as usize);
                    LUAU_ASSERT!(LUAU_INSN_OP(insn_at(target_idx)) == LuauOpcode::LOP_CALL as u32);
                }
                LuauOpcode::LOP_FASTCALL2 => {
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VJUMP!(LUAU_INSN_C(insn), i, self.insns, insnvalid);
                    let target_idx = i
                        .saturating_add(1)
                        .saturating_add(LUAU_INSN_C(insn) as usize);
                    LUAU_ASSERT!(LUAU_INSN_OP(insn_at(target_idx)) == LuauOpcode::LOP_CALL as u32);
                    VREG!(next1 as u8, func);
                }
                LuauOpcode::LOP_FASTCALL2K => {
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VJUMP!(LUAU_INSN_C(insn), i, self.insns, insnvalid);
                    let target_idx = i
                        .saturating_add(1)
                        .saturating_add(LUAU_INSN_C(insn) as usize);
                    LUAU_ASSERT!(LUAU_INSN_OP(insn_at(target_idx)) == LuauOpcode::LOP_CALL as u32);
                    VCONSTANY!(next1 as usize, self);
                }
                LuauOpcode::LOP_FASTCALL3 => {
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VJUMP!(LUAU_INSN_C(insn), i, self.insns, insnvalid);
                    let target_idx = i
                        .saturating_add(1)
                        .saturating_add(LUAU_INSN_C(insn) as usize);
                    LUAU_ASSERT!(LUAU_INSN_OP(insn_at(target_idx)) == LuauOpcode::LOP_CALL as u32);
                    VREG!((next1 & 0xff) as u8, func);
                    VREG!(((next1 >> 8) & 0xff) as u8, func);
                }
                LuauOpcode::LOP_COVERAGE => {}
                LuauOpcode::LOP_CAPTURE => {
                    let capture_type = LUAU_INSN_A(insn) as u8;
                    if capture_type == LuauCaptureType::LCT_VAL as u8 {
                        VREG!(LUAU_INSN_B(insn) as u8, func);
                    } else if capture_type == LuauCaptureType::LCT_REF as u8 {
                        VREG!(LUAU_INSN_B(insn) as u8, func);
                        open_captures.push(LUAU_INSN_B(insn) as u8);
                    } else if capture_type == LuauCaptureType::LCT_UPVAL as u8 {
                        VUPVAL!(LUAU_INSN_B(insn) as u8, func);
                    } else {
                        LUAU_ASSERT!(false, "Unsupported capture type");
                    }
                }
                LuauOpcode::LOP_NEWCLASSMEMBER => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    LUAU_ASSERT!(LUAU_INSN_B(insn) == 0);
                    VREG!(LUAU_INSN_C(insn) as u8, func);
                    VCONST!(next1 as usize, String, self);
                }
                LuauOpcode::LOP_GETUDATAKS | LuauOpcode::LOP_SETUDATAKS => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VCONST!(LUAU_INSN_AUX_KV16(next1) as usize, String, self);
                }
                LuauOpcode::LOP_NAMECALLUDATA => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VREG!(LUAU_INSN_B(insn) as u8, func);
                    VCONST!(LUAU_INSN_AUX_KV16(next1) as usize, String, self);
                    LUAU_ASSERT!(
                        LUAU_INSN_OP(next2) == LuauOpcode::LOP_CALL as u32
                            || LUAU_INSN_OP(next2) == LuauOpcode::LOP_CALLFB as u32
                    );
                }
                LuauOpcode::LOP_CMPPROTO => {
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    VJUMP!(LUAU_INSN_D(insn), i, self.insns, insnvalid);
                }
                LuauOpcode::LOP_NEWCLASS => {
                    LUAU_ASSERT!(nux_luau_common::FFlag::DebugLuauUserDefinedClasses.get());
                    VREG!(LUAU_INSN_A(insn) as u8, func);
                    let super_ = LUAU_INSN_B(insn) as u8;
                    LUAU_ASSERT!(super_ == 0xff || (super_ as usize) < func.maxstacksize as usize);
                    LUAU_ASSERT!(LUAU_INSN_C(insn) == 0);
                    VCONST!(next1 as usize, ClassShape, self);
                }
                _ => {
                    LUAU_ASSERT!(false, "Unsupported opcode");
                }
            }

            let op_len = get_op_length(op) as usize;
            i = i.saturating_add(op_len);
            LUAU_ASSERT!(i <= self.insns.len());
        }

        LUAU_ASSERT!(open_captures.is_empty());
    }
}
