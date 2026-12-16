use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::is_fast_call::isFastCall;
use nux_luau_common::functions::is_skip_c::isSkipC;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_c::LUAU_INSN_C;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

impl BytecodeBuilder<'_> {
    pub fn patch_skip_c(&mut self, jump_label: usize, target_label: usize) -> bool {
        LUAU_ASSERT!(jump_label < self.insns.len());

        let Some(&jump_insn) = self.insns.get(jump_label) else {
            return false;
        };

        let op = LuauOpcode::from(LUAU_INSN_OP(jump_insn) as u8);
        LUAU_ASSERT!(isSkipC(op) || isFastCall(op));
        LUAU_ASSERT!(LUAU_INSN_C(jump_insn) == 0);

        let offset = (target_label as i32)
            .wrapping_sub(jump_label as i32)
            .wrapping_sub(1);

        if (offset as u8) as i32 != offset {
            return false;
        }

        if let Some(slot) = self.insns.get_mut(jump_label) {
            *slot |= (offset as u32) << 24;
        }
        true
    }
}
