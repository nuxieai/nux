use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::sccp::Sccp;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub(crate) fn push_use(&mut self, op: BcOp, user: BcOp) {
        if op.kind == BcOpKind::Inst {
            if let Some(inst) = self.func_mut().instructions.get_mut(op.index as usize) {
                inst.uses.push(user);
            }
        } else {
            LUAU_ASSERT!(op.kind == BcOpKind::Phi);
            if let Some(phi) = self.func_mut().phis.get_mut(op.index as usize) {
                phi.uses.push(user);
            }
        }
    }
}
