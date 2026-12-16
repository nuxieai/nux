use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;

impl BcInstHelper<'_> {
    pub fn prepend_to(&mut self, block: BcOp) {
        self.operator_deref_mut().block = block;
        let op = self.op;
        let block_mut = self.graph.block_op(block);
        block_mut.ops.push_front(op);
    }
}
