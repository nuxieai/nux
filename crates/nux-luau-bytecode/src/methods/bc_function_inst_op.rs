use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_inst::BcInst;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn inst_op(&mut self, op: BcOp) -> Option<&mut BcInst> {
        if op.kind != BcOpKind::Inst {
            return None;
        }
        self.instructions.get_mut(op.index as usize)
    }
}
