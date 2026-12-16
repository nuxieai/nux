use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_proj::BcProj;

impl BcFunction {
    pub fn proj_op(&mut self, op: BcOp) -> Option<&mut BcProj> {
        if op.kind != BcOpKind::Proj {
            return None;
        }
        self.projections.get_mut(op.index as usize)
    }
}
