use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::vec::Vec;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::get_jump_target::getJumpTarget;
use nux_luau_common::functions::get_op_length::getOpLength;
use nux_luau_common::functions::is_fast_call::isFastCall;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_b::LUAU_INSN_B;
use nux_luau_common::macros::luau_insn_c::LUAU_INSN_C;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

impl BytecodeBuilder<'_> {
    pub fn validate_variadic(&self) {
        let mut variadic_seq = false;
        let mut insn_targets = Vec::with_capacity(self.insns.len());
        insn_targets.resize(self.insns.len(), false);

        let mut i = 0usize;
        while let Some(&insn) = self.insns.get(i) {
            let op = LuauOpcode::from(LUAU_INSN_OP(insn) as u8);

            let target = getJumpTarget(insn, i as u32);

            if let Ok(target_idx) = usize::try_from(target) {
                if !isFastCall(op) {
                    LUAU_ASSERT!(target_idx < self.insns.len());
                    if let Some(slot) = insn_targets.get_mut(target_idx) {
                        *slot = true;
                    }
                }
            }

            let op_len = usize::try_from(getOpLength(op)).unwrap_or(1).max(1);
            i = i.saturating_add(op_len);
            LUAU_ASSERT!(i <= self.insns.len());
        }

        let mut i = 0usize;
        while let Some(&insn) = self.insns.get(i) {
            let op = LuauOpcode::from(LUAU_INSN_OP(insn) as u8);

            if variadic_seq {
                LUAU_ASSERT!(!insn_targets.get(i).copied().unwrap_or(false));
            }

            if op == LuauOpcode::LOP_CALL || op == LuauOpcode::LOP_CALLFB {
                if LUAU_INSN_B(insn) == 0 {
                    LUAU_ASSERT!(variadic_seq);
                    variadic_seq = false;
                } else {
                    LUAU_ASSERT!(!variadic_seq);
                }

                if LUAU_INSN_C(insn) == 0 {
                    LUAU_ASSERT!(!variadic_seq);
                    variadic_seq = true;
                }
            } else if op == LuauOpcode::LOP_GETVARARGS && LUAU_INSN_B(insn) == 0 {
                LUAU_ASSERT!(!variadic_seq);
                variadic_seq = true;
            } else if (op == LuauOpcode::LOP_RETURN && LUAU_INSN_B(insn) == 0)
                || (op == LuauOpcode::LOP_SETLIST && LUAU_INSN_C(insn) == 0)
            {
                LUAU_ASSERT!(variadic_seq);
                variadic_seq = false;
            } else if op == LuauOpcode::LOP_FASTCALL {
                let call_target = i
                    .saturating_add(LUAU_INSN_C(insn) as usize)
                    .saturating_add(1);
                let target_insn = self.insns.get(call_target).copied();
                LUAU_ASSERT!(target_insn.is_some_and(
                    |w| LuauOpcode::from(LUAU_INSN_OP(w) as u8) == LuauOpcode::LOP_CALL
                ));

                if target_insn.is_some_and(|w| LUAU_INSN_B(w) == 0) {
                    LUAU_ASSERT!(variadic_seq);
                } else {
                    LUAU_ASSERT!(!variadic_seq);
                }
            } else if op == LuauOpcode::LOP_CLOSEUPVALS
                || op == LuauOpcode::LOP_NAMECALL
                || op == LuauOpcode::LOP_GETIMPORT
                || op == LuauOpcode::LOP_MOVE
                || op == LuauOpcode::LOP_GETUPVAL
                || op == LuauOpcode::LOP_GETGLOBAL
                || op == LuauOpcode::LOP_GETTABLEKS
                || op == LuauOpcode::LOP_COVERAGE
            {
            } else {
                LUAU_ASSERT!(!variadic_seq);
            }

            let op_len = usize::try_from(getOpLength(op)).unwrap_or(1).max(1);
            i = i.saturating_add(op_len);
            LUAU_ASSERT!(i <= self.insns.len());
        }

        LUAU_ASSERT!(!variadic_seq);
    }
}
