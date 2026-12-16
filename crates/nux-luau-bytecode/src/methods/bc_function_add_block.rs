use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_block::BcBlock;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn add_block(&mut self) -> BcOp {
        let idx = self.blocks.len() as u32;
        self.blocks.push(BcBlock::default());
        BcOp::bc_op_bc_op_kind_u32(BcOpKind::Block, idx)
    }
}
