use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;

impl BcInstHelper<'_> {
    pub fn append_to(&mut self, block: BcOp) {
        let op = self.op;
        if op.kind != BcOpKind::Inst
            || (op.index as usize) >= self.graph.instructions.len()
            || block.kind != BcOpKind::Block
            || (block.index as usize) >= self.graph.blocks.len()
        {
            return;
        }
        if let Some(inst) = self.operator_deref_mut() {
            inst.block = block;
        }
        if let Some(block_mut) = self.graph.block_op(block) {
            block_mut.append_instruction(op);
        }
    }
}
