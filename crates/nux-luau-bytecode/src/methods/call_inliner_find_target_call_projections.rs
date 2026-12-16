use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;

impl<'a> CallInliner<'a> {
    pub fn find_target_call_projections(&mut self) {
        let proj_len = self.caller.projections.len();
        for i in 0..proj_len {
            let Some(proj) = self.caller.projections.get(i).copied() else {
                break;
            };
            if proj.op == self.call_op {
                let proj_op =
                    BcOp::bc_op_bc_op_kind_u32(crate::enums::bc_op_kind::BcOpKind::Proj, i as u32);
                if self.call_projections.contains(&proj_op) {
                    continue;
                }
                let proj_idx = proj.index as usize;
                if proj_idx >= self.return_ops.len() {
                    self.return_ops
                        .resize(proj_idx.saturating_add(1), BcOp::new());
                }
                let phi_op = self.caller.add_phi();
                self.caller.add_use_phi(phi_op, proj_op);
                self.call_projections.insert(proj_op);
                if let Some(slot) = self.return_ops.get_mut(proj_idx) {
                    *slot = phi_op;
                }
            }
        }
    }
}
