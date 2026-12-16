use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_imm::BcImm;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn imm_op(&mut self, op: BcOp) -> Option<&mut BcImm> {
        if op.kind != BcOpKind::Imm {
            return None;
        }
        self.immediates.get_mut(op.index as usize)
    }
}
