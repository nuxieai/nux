use crate::records::bytecode_builder::BytecodeBuilder;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::macros::luau_insn_d::LUAU_INSN_D;
use nux_luau_common::macros::luau_insn_op::LUAU_INSN_OP;

impl BytecodeBuilder<'_> {
    pub fn fold_jumps(&mut self) {
        // if our function has long jumps, some processing below can make jump instructions not-jumps (e.g. JUMP->RETURN)
        // it's safer to skip this processing
        if self.has_long_jumps {
            return;
        }

        for jump in &mut self.jumps {
            let jump_label: u32 = jump.source;
            let Some(&jump_insn) = self.insns.get(jump_label as usize) else {
                continue;
            };

            let mut target_label: i32 = (jump_label as i32)
                .wrapping_add(1)
                .wrapping_add(LUAU_INSN_D(jump_insn));
            LUAU_ASSERT!((target_label as usize) < self.insns.len());
            let Some(&mut_first_target) = self.insns.get(target_label as usize) else {
                continue;
            };
            let mut target_insn: u32 = mut_first_target;

            while LUAU_INSN_OP(target_insn) == LuauOpcode::LOP_JUMP as u32
                && LUAU_INSN_D(target_insn) >= 0
            {
                target_label = target_label
                    .wrapping_add(1)
                    .wrapping_add(LUAU_INSN_D(target_insn));
                LUAU_ASSERT!((target_label as usize) < self.insns.len());
                let Some(&next_target_insn) = self.insns.get(target_label as usize) else {
                    break;
                };
                target_insn = next_target_insn;
            }

            let offset: i32 = target_label.wrapping_sub(jump_label as i32).wrapping_sub(1);

            // for unconditional jumps to RETURN, we can replace JUMP with RETURN
            if LUAU_INSN_OP(jump_insn) == LuauOpcode::LOP_JUMP as u32
                && LUAU_INSN_OP(target_insn) == LuauOpcode::LOP_RETURN as u32
            {
                if let Some(slot) = self.insns.get_mut(jump_label as usize) {
                    *slot = target_insn;
                }
            } else if i32::from(offset as i16) == offset {
                if let Some(slot) = self.insns.get_mut(jump_label as usize) {
                    let mut insn = *slot;
                    insn &= 0xffff;
                    insn |= ((offset as u16) as u32) << 16;
                    *slot = insn;
                }
            }

            jump.target = target_label as u32;
        }
    }
}
