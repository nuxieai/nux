use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block::BcBlock;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn block_op(&mut self, op: BcOp) -> Option<&mut BcBlock> {
        if op.kind != BcOpKind::Block {
            return None;
        }
        self.blocks.get_mut(op.index as usize)
    }
}
