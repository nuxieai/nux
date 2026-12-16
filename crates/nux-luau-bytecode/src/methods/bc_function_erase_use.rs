use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_function::BcFunction;
use crate::records::bc_op::BcOp;

impl BcFunction {
    pub fn erase_use(&mut self, user_op: BcOp, used_op: BcOp) {
        let uses = if used_op.kind == BcOpKind::Inst {
            self.instructions
                .get_mut(used_op.index as usize)
                .map(|i| &mut i.uses)
        } else if used_op.kind == BcOpKind::Phi {
            self.phis
                .get_mut(used_op.index as usize)
                .map(|p| &mut p.uses)
        } else {
            None
        };
        if let Some(uses) = uses {
            uses.retain(|op| *op != user_op);
        }
    }
}
