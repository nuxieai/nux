use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;
use nux_luau_common::enums::luau_opcode::LuauOpcode;

impl<'a> CallInliner<'a> {
    pub fn is_multi_consumer(&self, inst_op: BcOp) -> bool {
        let Some(inst) = self.caller.instructions.get(inst_op.index as usize) else {
            return false;
        };
        let imm_idx = match inst.op {
            LuauOpcode::LOP_SETLIST => 1,
            LuauOpcode::LOP_RETURN | LuauOpcode::LOP_CALLFB | LuauOpcode::LOP_CALL => 0,
            _ => return false,
        };
        inst.ops
            .get(imm_idx)
            .and_then(|op| self.caller.immediates.get(op.index as usize))
            .is_some_and(|imm| imm.value.as_int() < 0)
    }
}
