use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_op::BcOp;
use crate::records::sccp::Sccp;
use alloc::vec::Vec;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

impl<'func, 'ops> Sccp<'func, 'ops> {
    pub fn simplify_phis(&mut self) {
        let blocks: Vec<BcOp> = self.flow_worklist_set.iter().copied().collect();
        for block_op in blocks {
            let phis: Vec<BcOp> = self
                .func()
                .blocks
                .get(block_op.index as usize)
                .map(|b| b.phis.iter().copied().collect())
                .unwrap_or_default();
            for op in phis {
                LUAU_ASSERT!(op.kind == BcOpKind::Phi);
                let Some(operands) = self
                    .func()
                    .phis
                    .get(op.index as usize)
                    .map(|p| p.ops.clone())
                else {
                    continue;
                };
                let Some(&unique) = operands.first() else {
                    continue;
                };
                if operands.iter().skip(1).any(|operand| *operand != unique) {
                    continue;
                }
                for use_op in self.uses_of(op) {
                    if use_op.kind == BcOpKind::Inst {
                        self.replace_operand(use_op, op, unique);
                    } else if use_op.kind == BcOpKind::Phi {
                        self.replace_phi_operand(use_op, op, unique);
                    }
                    self.push_use(unique, use_op);
                }
                if let Some(phi) = self.func_mut().phis.get_mut(op.index as usize) {
                    phi.uses.clear();
                }
                if let Some(block) = self.func_mut().blocks.get_mut(block_op.index as usize) {
                    block.phis.retain(|candidate| *candidate != op);
                }
            }
        }
    }
}
