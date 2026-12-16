use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;

impl<'a> CallInliner<'a> {
    pub fn set_return_op(&mut self, idx: u32, op: BcOp) {
        let idx = idx as usize;
        if idx >= self.return_ops.len() {
            self.return_ops.resize(idx.saturating_add(1), BcOp::new());
        }

        let Some(&existing) = self.return_ops.get(idx) else {
            return;
        };
        if existing.kind == BcOpKind::None {
            if let Some(slot) = self.return_ops.get_mut(idx) {
                *slot = op;
            }
            return;
        }

        if existing.kind != BcOpKind::Phi {
            let phi_op = self.caller.add_phi();
            self.caller.add_use_phi(phi_op, existing);
            if let Some(slot) = self.return_ops.get_mut(idx) {
                *slot = phi_op;
            }
        } else {
            let exists = self
                .caller
                .phi(existing)
                .operator_deref()
                .is_some_and(|phi| phi.ops.contains(&op));
            if !exists {
                self.caller.add_use_phi(existing, op);
            }
        }
    }
}
