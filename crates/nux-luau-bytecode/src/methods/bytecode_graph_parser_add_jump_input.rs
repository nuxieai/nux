use crate::records::bc_op::BcOp;
use crate::records::bytecode_graph_parser::BytecodeGraphParser;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::functions::is_fast_call::is_fast_call;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> BytecodeGraphParser<'a> {
    pub fn add_jump_input(&mut self, inst: BcOp, target: i32) {
        let Some(opcode) = self
            .func
            .instructions
            .get(inst.index as usize)
            .map(|i| i.op)
        else {
            return;
        };
        LUAU_ASSERT!(!is_fast_call(opcode));
        if target < 0 {
            LUAU_ASSERT!(opcode == LuauOpcode::LOP_LOADB);
            return;
        }
        let target = target as u32;
        let it = self.block_by_pc.find(&target).copied();
        LUAU_ASSERT!(it.is_some());
        if let Some(bc_op) = it {
            self.func.add_use_inst(inst, bc_op);
        }
    }
}
