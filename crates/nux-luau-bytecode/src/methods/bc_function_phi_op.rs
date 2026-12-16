use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;
use crate::records::bc_phi::BcPhi;

impl BcFunction {
    pub fn phi_op(&mut self, op: BcOp) -> Option<&mut BcPhi> {
        if op.kind != BcOpKind::Phi {
            return None;
        }
        self.phis.get_mut(op.index as usize)
    }
}
