use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::call_inliner::CallInliner;

impl<'a> CallInliner<'a> {
    pub fn replace_call_usages_with_return_phis(&mut self) {
        for i in 0..self.caller_inst_size_before_inline {
            let Some(mut ops) = self
                .caller
                .instructions
                .get(i as usize)
                .map(|inst| inst.ops.clone())
            else {
                continue;
            };
            self.replace_call_usages_in_ops(
                BcOp::bc_op_bc_op_kind_u32(BcOpKind::Inst, i),
                &mut ops,
            );
            if let Some(inst) = self.caller.instructions.get_mut(i as usize) {
                inst.ops = ops;
            }
        }

        for i in 0..self.caller.phis.len() {
            let candidate = BcOp::bc_op_bc_op_kind_u32(BcOpKind::Phi, i as u32);

            let found = self.return_ops.iter().any(|op| op.operator_eq(&candidate));

            if !found {
                let Some(mut ops) = self.caller.phis.get(i).map(|phi| phi.ops.clone()) else {
                    continue;
                };
                self.replace_call_usages_in_ops(candidate, &mut ops);
                if let Some(phi) = self.caller.phis.get_mut(i) {
                    phi.ops = ops;
                }
            }
        }
    }
}
