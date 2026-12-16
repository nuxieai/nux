use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl BcInstHelper<'_> {
    pub fn insert_before(&mut self, target_op: BcOp) {
        let Some(op_block) = self
            .graph
            .instructions
            .get(target_op.index as usize)
            .map(|inst| inst.block)
        else {
            LUAU_ASSERT!(false);
            return;
        };

        self.operator_deref_mut().block = op_block;

        let self_op = self.op;
        let block = self.graph.block_op(op_block);
        let it = block.ops.iter().position(|&x| x == target_op);
        LUAU_ASSERT!(it.is_some());
        if let Some(index) = it {
            block.ops.insert(index, self_op);
        }
    }
}
