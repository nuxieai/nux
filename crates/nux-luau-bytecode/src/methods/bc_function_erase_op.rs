use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn erase_op(&mut self, op: BcOp) {
        if let Some(block) = self.instructions.get(op.index as usize).map(|i| i.block) {
            if let Some(b) = self.blocks.get_mut(block.index as usize) {
                b.ops.retain(|candidate| *candidate != op);
            }
        }
    }
}
