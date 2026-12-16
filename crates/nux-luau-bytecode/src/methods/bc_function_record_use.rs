use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub(crate) fn has_valid_producer(&self, used_op: BcOp) -> bool {
        match used_op.kind {
            BcOpKind::Inst => (used_op.index as usize) < self.instructions.len(),
            BcOpKind::Phi => (used_op.index as usize) < self.phis.len(),
            _ => true,
        }
    }

    pub fn record_use(&mut self, used_op: BcOp, user: BcOp) {
        if used_op.kind == BcOpKind::Inst {
            if let Some(inst) = self.inst_op(used_op) {
                inst.uses.push(user);
            }
        } else if used_op.kind == BcOpKind::Phi {
            if let Some(phi) = self.phi_op(used_op) {
                phi.uses.push(user);
            }
        }
    }
}
