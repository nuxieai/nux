use crate::enums::bc_op_kind::BcOpKind;
use crate::records::bc_inst_helper::BcInstHelper;
use crate::records::bc_op::BcOp;

impl BcInstHelper<'_> {
    pub(crate) fn set_bc_op(&mut self, input_idx: u32, op: BcOp) {
        let idx = input_idx as usize;
        let Some(inst_mut) = self.operator_deref_mut() else {
            return;
        };
        if idx >= inst_mut.ops.len() {
            inst_mut.ops.resize(input_idx.saturating_add(1));
        }
        if let Some(slot) = inst_mut.ops.get_mut(idx) {
            *slot = op;
        }

        let user = self.op;
        if op.kind == BcOpKind::Inst {
            if let Some(inst) = self.graph.instructions.get_mut(op.index as usize) {
                if !inst.uses.contains(&user) {
                    inst.uses.push(user);
                }
            }
        } else if op.kind == BcOpKind::Phi {
            if let Some(phi) = self.graph.phis.get_mut(op.index as usize) {
                if !phi.uses.contains(&user) {
                    phi.uses.push(user);
                }
            }
        }
    }

    pub(crate) fn operator_deref_mut(&mut self) -> Option<&mut crate::records::bc_inst::BcInst> {
        self.graph.inst_op(self.op)
    }
}
