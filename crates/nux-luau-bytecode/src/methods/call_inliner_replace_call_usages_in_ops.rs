use crate::records::bc_op::BcOp;
use crate::records::bc_proj::BcProj;
use crate::type_aliases::bc_ops::BcOps;

use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'a> crate::records::call_inliner::CallInliner<'a> {
    pub fn replace_call_usages_in_ops(&mut self, consumer: BcOp, ops: &mut BcOps) {
        for op in ops.iter_mut() {
            if let Some(proj_op) = self.call_projections.get(op) {
                let Some(proj) = self.caller.proj_op(*proj_op) else {
                    continue;
                };
                LUAU_ASSERT!((proj.index as usize) < self.return_ops.len());
                if let Some(&ret_op) = self.return_ops.get(proj.index as usize) {
                    *op = ret_op;
                }
                self.caller.record_use(*op, consumer);
            }
        }
    }
}
