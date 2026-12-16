use crate::records::bc_block::BcBlock;
use crate::records::bytecode_graph_serializer::BytecodeGraphSerializer;
use crate::records::jump_info::JumpInfo;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::is_jump_d::isJumpD;
use nux_luau_common::functions::is_skip_c::isSkipC;

impl BytecodeGraphSerializer<'_, '_> {
    pub fn patch_jump(&mut self, jump: &JumpInfo) {
        let Some(target) = self.func.blocks.get(jump.targetBlock.index as usize) else {
            self.error = true;
            return;
        };
        let target_startpc = target.startpc;
        if target_startpc == BcBlock::K_BLOCK_NO_START_PC {
            self.error = true;
            return;
        }

        if isJumpD(jump.op) {
            if !self
                .bcb
                .patch_jump_d(jump.instructionPC as usize, target_startpc as usize)
            {
                self.error = true;
            }
        } else if isSkipC(jump.op) {
            if !self
                .bcb
                .patch_skip_c(jump.instructionPC as usize, target_startpc as usize)
            {
                self.error = true;
            }
        } else if jump.op == LuauOpcode::LOP_JUMPX
            && !self
                .bcb
                .patch_jump_e(jump.instructionPC as usize, target_startpc as usize)
        {
            self.error = true;
        }
    }
}
