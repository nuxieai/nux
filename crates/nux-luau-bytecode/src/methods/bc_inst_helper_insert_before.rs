use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;

impl BcInstHelper<'_> {
    pub fn insert_before(&mut self, target_op: BcOp) {
        let self_op = self.op;
        if self_op.kind != BcOpKind::Inst
            || (self_op.index as usize) >= self.graph.instructions.len()
            || target_op.kind != BcOpKind::Inst
        {
            return;
        }
        let Some(op_block) = self
            .graph
            .instructions
            .get(target_op.index as usize)
            .map(|inst| inst.block)
        else {
            return;
        };

        let Some(index) = self
            .graph
            .blocks
            .get(op_block.index as usize)
            .filter(|_| op_block.kind == BcOpKind::Block)
            .and_then(|block| block.ops.iter().position(|&x| x == target_op))
        else {
            return;
        };

        if let Some(inst) = self.operator_deref_mut() {
            inst.block = op_block;
        }
        if let Some(block) = self.graph.block_op(op_block) {
            block.ops.insert(index, self_op);
        }
    }
}
